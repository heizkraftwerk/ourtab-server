//! Expense tags, owned by a group.

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DbErr, EntityTrait,
    ModelTrait, QueryFilter, QueryOrder, SqlErr,
};
use uuid::Uuid;

use crate::{
    entities::{categories, prelude::*},
    error::{AppError, AppResult},
};

use super::membership;

const MAX_CATEGORY_NAME_LENGTH: usize = 50;

/// Trim and check a category name: 1 to `MAX_CATEGORY_NAME_LENGTH`(50) characters.
///
/// # Errors
///
/// `Validation` if empty or too long after trimming.
fn validate_name(raw: &str) -> AppResult<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_CATEGORY_NAME_LENGTH {
        return Err(AppError::Validation(
            "category name must be between 1 and 50 characters".into(),
        ));
    }
    Ok(name.to_owned())
}

/// Turn the unique-index violation from `uq_categories_group_name` into a
/// `Conflict`; every other database error passes through as `Internal`.
fn map_unique(err: DbErr) -> AppError {
    match err.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_)) => {
            AppError::Conflict("this group already has a category with that name".into())
        }
        _ => err.into(),
    }
}

/// The group's categories, sorted by name.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a current member
pub async fn list<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    group_id: Uuid,
) -> AppResult<Vec<categories::Model>> {
    membership::require_member_of(db, group_id, actor).await?;
    Ok(Categories::find()
        .filter(categories::Column::GroupId.eq(group_id))
        .order_by_asc(categories::Column::Name)
        .all(db)
        .await?)
}

/// Add a category to the group. Names are unique per group ignoring case,
/// so "Food" and "food" cannot coexist.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a current member
/// - `Conflict` if the group is archived or already has that name
/// - `Validation` for an empty or overlong name
pub async fn create<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    group_id: Uuid,
    name: &str,
) -> AppResult<categories::Model> {
    membership::require_member_of(db, group_id, actor).await?;
    membership::require_writable_group(db, group_id).await?;
    categories::ActiveModel {
        id: Set(Uuid::now_v7()),
        group_id: Set(group_id),
        name: Set(validate_name(name)?),
        created_at: Set(Utc::now().into()),
    }
    .insert(db)
    .await
    .map_err(map_unique)
}

/// Rename a category. Its tags on expenses are unaffected.
///
/// # Errors
///
/// - `NotFound` if the category does not exist
/// - `Forbidden` if `actor` is not a current member of its group
/// - `Conflict` if the group is archived or already has that name
/// - `Validation` for an empty or overlong name
pub async fn rename<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    category_id: Uuid,
    name: &str,
) -> AppResult<categories::Model> {
    let category = require_writable_category(db, actor, category_id).await?;
    let mut active: categories::ActiveModel = category.into();
    active.name = Set(validate_name(name)?);
    active.update(db).await.map_err(map_unique)
}

/// Delete a category. This is a hard delete: the junction rows cascade, so
/// expenses that carried the tag simply lose it and are otherwise untouched.
///
/// # Errors
///
/// - `NotFound` if the category does not exist
/// - `Forbidden` if `actor` is not a current member of its group
/// - `Conflict` if the group is archived
pub async fn delete<C: ConnectionTrait>(db: &C, actor: Uuid, category_id: Uuid) -> AppResult<()> {
    let category = require_writable_category(db, actor, category_id).await?;
    category.delete(db).await?;
    Ok(())
}

/// Load a category for a write and check that `actor` may modify it:
/// current member of its group, group not archived.
///
/// # Errors
///
/// - `NotFound` if the category does not exist
/// - `Forbidden` if `actor` is not a current member
/// - `Conflict` if the group is archived
async fn require_writable_category<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    category_id: Uuid,
) -> AppResult<categories::Model> {
    let category = Categories::find_by_id(category_id)
        .one(db)
        .await?
        .ok_or_else(|| AppError::NotFound("category not found".into()))?;
    membership::require_member_of(db, category.group_id, actor).await?;
    membership::require_writable_group(db, category.group_id).await?;
    Ok(category)
}

/// Resolve category ids for tagging an expense. Duplicates are collapsed;
/// every id must exist and belong to `group_id`. Returns the matching rows.
///
/// # Errors
///
/// `Validation` if any id is unknown or belongs to another group.
pub async fn require_in_group<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<categories::Model>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut unique = ids.to_vec();
    unique.sort();
    unique.dedup();
    let found = Categories::find()
        .filter(categories::Column::Id.is_in(unique.clone()))
        .filter(categories::Column::GroupId.eq(group_id))
        .all(db)
        .await?;
    if found.len() != unique.len() {
        return Err(AppError::Validation(
            "one or more categories do not belong to this group".into(),
        ));
    }
    Ok(found)
}
