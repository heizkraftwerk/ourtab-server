//! Expenses: create, edit, soft-delete, read, list. Every write reverses the
//! old balance effect, applies the new one, and records a snapshot.

use std::collections::HashMap;

use chrono::{NaiveDate, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait,
    DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect, TransactionTrait,
};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::{
    entities::{
        categories, expense_categories, expense_splits, expenses, prelude::*,
        sea_orm_active_enums::ActivityKind,
    },
    error::{AppError, AppResult},
};

use super::{
    activity, balances, categories as category_service, membership,
    split::{self, SplitSpec},
};

pub(crate) const MAX_DESCRIPTION_LENGTH: usize = 200;
pub(crate) const MAX_NOTES_LENGTH: usize = 2000;
pub(crate) const MAX_PAGE_SIZE: usize = 200;

#[derive(Debug, Clone)]
pub struct ExpenseInput {
    pub description: String,
    pub amount_minor: i64,
    pub paid_by_id: Uuid,
    pub spent_on: NaiveDate,
    pub split: SplitSpec,
    pub notes: Option<String>,
    pub category_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExpenseDetail {
    pub expense: expenses::Model,
    pub splits: Vec<expense_splits::Model>,
    pub categories: Vec<categories::Model>,
}

/// Keyset cursor: the `(spent_on, id)` of the last expense seen.
#[derive(Debug, Clone, Copy)]
pub struct ExpenseCursor {
    pub spent_on: NaiveDate,
    pub id: Uuid,
}

/// Trim and check a description: 1 to 200 characters.
///
/// # Errors
///
/// `Validation` if empty or too long after trimming.
fn validate_description(raw: &str) -> AppResult<String> {
    let d = raw.trim();
    if d.is_empty() || d.chars().count() > MAX_DESCRIPTION_LENGTH {
        return Err(AppError::Validation(format!(
            "description must be between 1 and {} characters",
            MAX_DESCRIPTION_LENGTH
        )));
    }
    Ok(d.to_owned())
}

/// Trim optional notes; blank notes become `None`. At most 2000 characters.
///
/// # Errors
///
/// `Validation` if too long.
fn validate_notes(notes: Option<String>) -> AppResult<Option<String>> {
    match notes.map(|n| n.trim().to_owned()) {
        Some(n) if n.is_empty() => Ok(None),
        Some(n) if n.chars().count() > MAX_NOTES_LENGTH => Err(AppError::Validation(format!(
            "notes are limited to {} characters",
            MAX_NOTES_LENGTH
        ))),
        other => Ok(other),
    }
}

/// Balance deltas for an expense's split rows. Always computed from the
/// stored rows, so the incremental path and [`balances::rebuild`] agree by
/// construction.
fn split_deltas(payer: Uuid, splits: &[expense_splits::Model]) -> Vec<balances::PairDelta> {
    balances::expense_deltas(payer, splits.iter().map(|s| (s.user_id, s.amount_minor)))
}

/// An [`ExpenseInput`] after validation: trimmed text, computed shares, and
/// category rows resolved against the group. Produced by [`validate`].
struct ValidatedExpense {
    description: String,
    notes: Option<String>,
    shares: Vec<split::Share>,
    categories: Vec<categories::Model>,
}

/// Validate an [`ExpenseInput`] against the database and compute its
/// shares: the payer and everyone in the split must be current members of
/// the group, and every category must belong to it.
///
/// # Errors
///
/// `Validation` for any failed check, including those from
/// [`split::compute_shares`].
async fn validate<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
    input: &ExpenseInput,
) -> AppResult<ValidatedExpense> {
    let description = validate_description(&input.description)?;
    let notes = validate_notes(input.notes.clone())?;
    let shares = split::compute_shares(input.amount_minor, &input.split)?;

    let members = membership::active_member_ids(db, group_id).await?;
    if !members.contains(&input.paid_by_id) {
        return Err(AppError::Validation(
            "the payer must be a member of the group".into(),
        ));
    }
    if let Some(outsider) = shares.iter().find(|s| !members.contains(&s.user_id)) {
        return Err(AppError::Validation(format!(
            "user {} is not a member of the group",
            outsider.user_id
        )));
    }
    let categories = category_service::require_in_group(db, group_id, &input.category_ids).await?;
    Ok(ValidatedExpense {
        description,
        notes,
        shares,
        categories,
    })
}

/// Record a new expense in the group.
///
/// In one transaction: inserts the expense, its split rows, and its
/// category tags; applies the resulting balance deltas (everyone in the
/// split owes the payer their share); and records an `expense_created`
/// feed entry with a snapshot of the result.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a current member
/// - `Conflict` if the group is archived
/// - `Validation` for invalid input (see `validate`)
pub async fn create(
    db: &DatabaseConnection,
    actor: Uuid,
    group_id: Uuid,
    input: ExpenseInput,
) -> AppResult<ExpenseDetail> {
    let txn = db.begin().await?;
    membership::require_member_of(&txn, group_id, actor).await?;
    membership::require_writable_group(&txn, group_id).await?;
    let validated = validate(&txn, group_id, &input).await?;

    let now = Utc::now();
    let expense = expenses::ActiveModel {
        id: Set(Uuid::now_v7()),
        group_id: Set(group_id),
        description: Set(validated.description),
        amount_minor: Set(input.amount_minor),
        paid_by_id: Set(input.paid_by_id),
        spent_on: Set(input.spent_on),
        split_method: Set(input.split.method()),
        notes: Set(validated.notes),
        created_by_id: Set(actor),
        created_at: Set(now.into()),
        updated_at: Set(now.into()),
        deleted_at: Set(None),
    }
    .insert(&txn)
    .await?;

    let splits = insert_splits(&txn, expense.id, &validated.shares).await?;
    insert_categories(&txn, expense.id, &validated.categories).await?;
    balances::apply(&txn, group_id, split_deltas(expense.paid_by_id, &splits)).await?;

    let detail = ExpenseDetail {
        expense,
        splits,
        categories: validated.categories,
    };
    activity::record(
        &txn,
        group_id,
        actor,
        ActivityKind::ExpenseCreated,
        Some(detail.expense.id),
        json!({ "after": detail }),
    )
    .await?;
    txn.commit().await?;
    Ok(detail)
}

/// Replace an expense's fields, split, and categories with `input`.
///
/// Any current member may edit any expense in the group. In one
/// transaction: locks the expense row, validates the new input, updates the
/// row, replaces the split and tag rows, reverses the old balance deltas
/// and applies the new ones, and records an `expense_updated` feed entry
/// with before and after snapshots.
///
/// # Errors
///
/// - `NotFound` if the expense does not exist
/// - `Forbidden` if `actor` is not a current member of its group
/// - `Conflict` if the group is archived or the expense is deleted
/// - `Validation` for invalid input (see `validate`)
pub async fn update(
    db: &DatabaseConnection,
    actor: Uuid,
    expense_id: Uuid,
    input: ExpenseInput,
) -> AppResult<ExpenseDetail> {
    let txn = db.begin().await?;
    let before = lock_for_write(&txn, actor, expense_id).await?;
    let group_id = before.expense.group_id;
    let validated = validate(&txn, group_id, &input).await?;

    let old_deltas = split_deltas(before.expense.paid_by_id, &before.splits);

    let mut active: expenses::ActiveModel = before.expense.clone().into();
    active.description = Set(validated.description);
    active.amount_minor = Set(input.amount_minor);
    active.paid_by_id = Set(input.paid_by_id);
    active.spent_on = Set(input.spent_on);
    active.split_method = Set(input.split.method());
    active.notes = Set(validated.notes);
    active.updated_at = Set(Utc::now().into());
    let expense = active.update(&txn).await?;

    ExpenseSplits::delete_many()
        .filter(expense_splits::Column::ExpenseId.eq(expense_id))
        .exec(&txn)
        .await?;
    ExpenseCategories::delete_many()
        .filter(expense_categories::Column::ExpenseId.eq(expense_id))
        .exec(&txn)
        .await?;
    let splits = insert_splits(&txn, expense_id, &validated.shares).await?;
    insert_categories(&txn, expense_id, &validated.categories).await?;

    let new_deltas = split_deltas(expense.paid_by_id, &splits);
    balances::apply(
        &txn,
        group_id,
        balances::negate(&old_deltas).into_iter().chain(new_deltas),
    )
    .await?;

    let after = ExpenseDetail {
        expense,
        splits,
        categories: validated.categories,
    };
    activity::record(
        &txn,
        group_id,
        actor,
        ActivityKind::ExpenseUpdated,
        Some(expense_id),
        json!({ "before": before, "after": after }),
    )
    .await?;
    txn.commit().await?;
    Ok(after)
}

/// Soft-delete an expense.
///
/// The row and its splits stay in place with `deleted_at` set, so the feed
/// can still show what it was and a restore is possible later. In one
/// transaction: locks the row, marks it deleted, reverses its balance
/// deltas, and records an `expense_deleted` feed entry with a snapshot.
///
/// # Errors
///
/// - `NotFound` if the expense does not exist
/// - `Forbidden` if `actor` is not a current member of its group
/// - `Conflict` if the group is archived or the expense is already deleted
pub async fn delete(db: &DatabaseConnection, actor: Uuid, expense_id: Uuid) -> AppResult<()> {
    let txn = db.begin().await?;
    let before = lock_for_write(&txn, actor, expense_id).await?;
    let group_id = before.expense.group_id;

    let deltas = split_deltas(before.expense.paid_by_id, &before.splits);
    let mut active: expenses::ActiveModel = before.expense.clone().into();
    let now = Utc::now();
    active.deleted_at = Set(Some(now.into()));
    active.updated_at = Set(now.into());
    active.update(&txn).await?;

    balances::apply(&txn, group_id, balances::negate(&deltas)).await?;
    activity::record(
        &txn,
        group_id,
        actor,
        ActivityKind::ExpenseDeleted,
        Some(expense_id),
        json!({ "before": before }),
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

/// Read one expense with its splits and categories. Deleted expenses are
/// returned too, with `deleted_at` set, because feed entries link to them.
///
/// # Errors
///
/// - `NotFound` if the expense does not exist
/// - `Forbidden` if `actor` is not a current member of its group
pub async fn get<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    expense_id: Uuid,
) -> AppResult<ExpenseDetail> {
    let expense = Expenses::find_by_id(expense_id)
        .one(db)
        .await?
        .ok_or_else(|| AppError::NotFound("expense not found".into()))?;
    membership::require_member_of(db, expense.group_id, actor).await?;
    let mut details = load_details(db, vec![expense]).await?;
    Ok(details.remove(0))
}

/// A page of the group's active (non-deleted) expenses, newest `spent_on`
/// first, with splits and categories attached.
///
/// Pagination is keyset on `(spent_on, id)`, served by the partial index
/// `idx_expenses_group_list`, so every page costs the same regardless of
/// how far back it is. Pass the last expense of a page as `cursor` to get
/// the next. `limit` is clamped to 1..=MAX_PAGE_SIZE(200).
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a current member
pub async fn list<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    group_id: Uuid,
    cursor: Option<ExpenseCursor>,
    limit: u64,
) -> AppResult<Vec<ExpenseDetail>> {
    membership::require_member_of(db, group_id, actor).await?;
    let mut query = Expenses::find()
        .filter(expenses::Column::GroupId.eq(group_id))
        .filter(expenses::Column::DeletedAt.is_null());
    if let Some(c) = cursor {
        query = query.filter(
            Condition::any()
                .add(expenses::Column::SpentOn.lt(c.spent_on))
                .add(
                    Condition::all()
                        .add(expenses::Column::SpentOn.eq(c.spent_on))
                        .add(expenses::Column::Id.lt(c.id)),
                ),
        );
    }
    let rows = query
        .order_by_desc(expenses::Column::SpentOn)
        .order_by_desc(expenses::Column::Id)
        .limit(limit.clamp(1, MAX_PAGE_SIZE as u64))
        .all(db)
        .await?;
    load_details(db, rows).await
}

/// Load an expense with `SELECT ... FOR UPDATE` and check that `actor` may
/// modify it. The lock holds until the surrounding transaction ends, so two
/// concurrent edits of the same expense are applied one after the other.
///
/// # Errors
///
/// - `NotFound` if the expense does not exist
/// - `Forbidden` if `actor` is not a current member of its group
/// - `Conflict` if the group is archived or the expense is deleted
async fn lock_for_write<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    expense_id: Uuid,
) -> AppResult<ExpenseDetail> {
    let expense = Expenses::find_by_id(expense_id)
        .lock_exclusive()
        .one(db)
        .await?
        .ok_or_else(|| AppError::NotFound("expense not found".into()))?;
    membership::require_member_of(db, expense.group_id, actor).await?;
    membership::require_writable_group(db, expense.group_id).await?;
    if expense.deleted_at.is_some() {
        return Err(AppError::Conflict("this expense has been deleted".into()));
    }
    let mut details = load_details(db, vec![expense]).await?;
    Ok(details.remove(0))
}

/// Insert one split row per share and return the inserted rows.
///
/// # Errors
///
/// Database errors only.
async fn insert_splits<C: ConnectionTrait>(
    db: &C,
    expense_id: Uuid,
    shares: &[split::Share],
) -> AppResult<Vec<expense_splits::Model>> {
    let rows: Vec<expense_splits::ActiveModel> = shares
        .iter()
        .map(|s| expense_splits::ActiveModel {
            expense_id: Set(expense_id),
            user_id: Set(s.user_id),
            amount_minor: Set(s.amount_minor),
            weight: Set(s.weight),
        })
        .collect();
    Ok(ExpenseSplits::insert_many(rows)
        .exec_with_returning(db)
        .await?)
}

/// Insert the junction rows tagging an expense with `categories`. An empty
/// list inserts nothing.
///
/// # Errors
///
/// Database errors only.
async fn insert_categories<C: ConnectionTrait>(
    db: &C,
    expense_id: Uuid,
    categories: &[categories::Model],
) -> AppResult<()> {
    let rows: Vec<expense_categories::ActiveModel> = categories
        .iter()
        .map(|c| expense_categories::ActiveModel {
            expense_id: Set(expense_id),
            category_id: Set(c.id),
        })
        .collect();
    // An empty list is a no-op in SeaORM 2.0: no SQL is executed.
    ExpenseCategories::insert_many(rows).exec(db).await?;
    Ok(())
}

/// Attach splits and categories to a batch of expenses using two queries
/// total, regardless of batch size. Splits are ordered by user id and
/// categories by name. Output order matches `rows`.
///
/// # Errors
///
/// Database errors only.
async fn load_details<C: ConnectionTrait>(
    db: &C,
    rows: Vec<expenses::Model>,
) -> AppResult<Vec<ExpenseDetail>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = rows.iter().map(|e| e.id).collect();

    let mut splits_by_expense: HashMap<Uuid, Vec<expense_splits::Model>> = HashMap::new();
    for s in ExpenseSplits::find()
        .filter(expense_splits::Column::ExpenseId.is_in(ids.clone()))
        .order_by_asc(expense_splits::Column::UserId)
        .all(db)
        .await?
    {
        splits_by_expense.entry(s.expense_id).or_default().push(s);
    }

    let links = ExpenseCategories::find()
        .filter(expense_categories::Column::ExpenseId.is_in(ids))
        .find_also_related(Categories)
        .all(db)
        .await?;
    let mut categories_by_expense: HashMap<Uuid, Vec<categories::Model>> = HashMap::new();
    for (link, category) in links {
        if let Some(category) = category {
            categories_by_expense
                .entry(link.expense_id)
                .or_default()
                .push(category);
        }
    }
    for list in categories_by_expense.values_mut() {
        list.sort_by(|a, b| a.name.cmp(&b.name));
    }

    Ok(rows
        .into_iter()
        .map(|expense| ExpenseDetail {
            splits: splits_by_expense.remove(&expense.id).unwrap_or_default(),
            categories: categories_by_expense
                .remove(&expense.id)
                .unwrap_or_default(),
            expense,
        })
        .collect())
}
