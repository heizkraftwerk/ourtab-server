//! Settle-ups: one member paying another inside a group.

use chrono::{NaiveDate, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait,
    DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect, TransactionTrait,
};
use serde_json::json;
use uuid::Uuid;

use crate::{
    entities::{payments, prelude::*, sea_orm_active_enums::ActivityKind},
    error::{AppError, AppResult},
};

use super::{activity, balances, expenses, membership};

#[derive(Debug, Clone)]
pub struct PaymentInput {
    pub from_user_id: Uuid,
    pub to_user_id: Uuid,
    pub amount_minor: i64,
    pub paid_on: NaiveDate,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct PaymentCursor {
    pub paid_on: NaiveDate,
    pub id: Uuid,
}

/// Check a [`PaymentInput`] against the group: positive amount, two
/// different people, both current members. Returns the trimmed notes
/// (`None` if blank).
///
/// # Errors
///
/// `Validation` for any failed check or notes over 2000 characters.
async fn validate<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
    input: &PaymentInput,
) -> AppResult<Option<String>> {
    if input.amount_minor <= 0 {
        return Err(AppError::Validation("amount must be positive".into()));
    }
    if input.from_user_id == input.to_user_id {
        return Err(AppError::Validation(
            "a payment needs two different people".into(),
        ));
    }
    let members = membership::active_member_ids(db, group_id).await?;
    if !members.contains(&input.from_user_id) || !members.contains(&input.to_user_id) {
        return Err(AppError::Validation(
            "both people must be members of the group".into(),
        ));
    }
    match input.notes.as_deref().map(str::trim) {
        Some("") | None => Ok(None),
        Some(n) if n.chars().count() > expenses::MAX_NOTES_LENGTH => Err(AppError::Validation(
            format!(
                "notes are limited to {} characters",
                expenses::MAX_NOTES_LENGTH
            )
            .into(),
        )),
        Some(n) => Ok(Some(n.to_owned())),
    }
}

/// Record that `from_user_id` paid `to_user_id` inside the group.
///
/// In one transaction: inserts the payment, reduces what `from` owes `to`
/// by the amount, and records a `payment_created` feed entry with a
/// snapshot. Any current member may record a payment between any two
/// members.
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
    input: PaymentInput,
) -> AppResult<payments::Model> {
    let txn = db.begin().await?;
    membership::require_member_of(&txn, group_id, actor).await?;
    membership::require_writable_group(&txn, group_id).await?;
    let notes = validate(&txn, group_id, &input).await?;

    let now = Utc::now();
    let payment = payments::ActiveModel {
        id: Set(Uuid::now_v7()),
        group_id: Set(group_id),
        from_user_id: Set(input.from_user_id),
        to_user_id: Set(input.to_user_id),
        amount_minor: Set(input.amount_minor),
        paid_on: Set(input.paid_on),
        notes: Set(notes),
        created_by_id: Set(actor),
        created_at: Set(now.into()),
        updated_at: Set(now.into()),
        deleted_at: Set(None),
    }
    .insert(&txn)
    .await?;
    let delta = balances::payment_delta(
        payment.from_user_id,
        payment.to_user_id,
        payment.amount_minor,
    );
    balances::apply(&txn, group_id, [delta]).await?;
    activity::record(
        &txn,
        group_id,
        actor,
        ActivityKind::PaymentCreated,
        Some(payment.id),
        json!({ "after": payment }),
    )
    .await?;
    txn.commit().await?;
    Ok(payment)
}

/// Replace a payment's parties, amount, date, and notes.
///
/// In one transaction: locks the row, validates the new input, updates it,
/// reverses the old balance delta and applies the new one, and records a
/// `payment_updated` feed entry with before and after snapshots.
///
/// # Errors
///
/// - `NotFound` if the payment does not exist
/// - `Forbidden` if `actor` is not a current member of its group
/// - `Conflict` if the group is archived or the payment is deleted
/// - `Validation` for invalid input (see `validate`)
pub async fn update(
    db: &DatabaseConnection,
    actor: Uuid,
    payment_id: Uuid,
    input: PaymentInput,
) -> AppResult<payments::Model> {
    let txn = db.begin().await?;
    let before = lock_for_write(&txn, actor, payment_id).await?;
    let group_id = before.group_id;
    let notes = validate(&txn, group_id, &input).await?;

    let old = balances::payment_delta(before.from_user_id, before.to_user_id, before.amount_minor);
    let new = balances::payment_delta(input.from_user_id, input.to_user_id, input.amount_minor);

    let mut active: payments::ActiveModel = before.clone().into();
    active.from_user_id = Set(input.from_user_id);
    active.to_user_id = Set(input.to_user_id);
    active.amount_minor = Set(input.amount_minor);
    active.paid_on = Set(input.paid_on);
    active.notes = Set(notes);
    active.updated_at = Set(Utc::now().into());
    let after = active.update(&txn).await?;

    balances::apply(&txn, group_id, [old.negated(), new]).await?;
    activity::record(
        &txn,
        group_id,
        actor,
        ActivityKind::PaymentUpdated,
        Some(payment_id),
        json!({ "before": before, "after": after }),
    )
    .await?;
    txn.commit().await?;
    Ok(after)
}

/// Soft-delete a payment: the row stays with `deleted_at` set, its balance
/// effect is reversed, and a `payment_deleted` feed entry is recorded, all
/// in one transaction.
///
/// # Errors
///
/// - `NotFound` if the payment does not exist
/// - `Forbidden` if `actor` is not a current member of its group
/// - `Conflict` if the group is archived or the payment is already deleted
pub async fn delete(db: &DatabaseConnection, actor: Uuid, payment_id: Uuid) -> AppResult<()> {
    let txn = db.begin().await?;
    let before = lock_for_write(&txn, actor, payment_id).await?;
    let group_id = before.group_id;
    let delta =
        balances::payment_delta(before.from_user_id, before.to_user_id, before.amount_minor);

    let mut active: payments::ActiveModel = before.clone().into();
    let now = Utc::now();
    active.deleted_at = Set(Some(now.into()));
    active.updated_at = Set(now.into());
    active.update(&txn).await?;

    balances::apply(&txn, group_id, [delta.negated()]).await?;
    activity::record(
        &txn,
        group_id,
        actor,
        ActivityKind::PaymentDeleted,
        Some(payment_id),
        json!({ "before": before }),
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

/// Read one payment. Deleted payments are returned too, with `deleted_at`
/// set, because feed entries link to them.
///
/// # Errors
///
/// - `NotFound` if the payment does not exist
/// - `Forbidden` if `actor` is not a current member of its group
pub async fn get<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    payment_id: Uuid,
) -> AppResult<payments::Model> {
    let payment = Payments::find_by_id(payment_id)
        .one(db)
        .await?
        .ok_or_else(|| AppError::NotFound("payment not found".into()))?;
    membership::require_member_of(db, payment.group_id, actor).await?;
    Ok(payment)
}

/// A page of the group's active (non-deleted) payments, newest `paid_on`
/// first. Keyset pagination on `(paid_on, id)` served by
/// `idx_payments_group_list`; pass the last payment of a page as `cursor`
/// for the next. `limit` is clamped to 1..=200.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a current member
pub async fn list<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    group_id: Uuid,
    cursor: Option<PaymentCursor>,
    limit: u64,
) -> AppResult<Vec<payments::Model>> {
    membership::require_member_of(db, group_id, actor).await?;
    let mut query = Payments::find()
        .filter(payments::Column::GroupId.eq(group_id))
        .filter(payments::Column::DeletedAt.is_null());
    if let Some(c) = cursor {
        query = query.filter(
            Condition::any()
                .add(payments::Column::PaidOn.lt(c.paid_on))
                .add(
                    Condition::all()
                        .add(payments::Column::PaidOn.eq(c.paid_on))
                        .add(payments::Column::Id.lt(c.id)),
                ),
        );
    }
    Ok(query
        .order_by_desc(payments::Column::PaidOn)
        .order_by_desc(payments::Column::Id)
        .limit(limit.clamp(1, 200))
        .all(db)
        .await?)
}

/// Load a payment with `SELECT ... FOR UPDATE` and check that `actor` may
/// modify it. The lock holds until the surrounding transaction ends.
///
/// # Errors
///
/// - `NotFound` if the payment does not exist
/// - `Forbidden` if `actor` is not a current member of its group
/// - `Conflict` if the group is archived or the payment is deleted
async fn lock_for_write<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    payment_id: Uuid,
) -> AppResult<payments::Model> {
    let payment = Payments::find_by_id(payment_id)
        .lock_exclusive()
        .one(db)
        .await?
        .ok_or_else(|| AppError::NotFound("payment not found".into()))?;
    membership::require_member_of(db, payment.group_id, actor).await?;
    membership::require_writable_group(db, payment.group_id).await?;
    if payment.deleted_at.is_some() {
        return Err(AppError::Conflict("this payment has been deleted".into()));
    }
    Ok(payment)
}
