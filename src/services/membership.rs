//! Group lookup and membership checks shared by the other services.

use std::collections::HashSet;

use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter};
use uuid::Uuid;

use crate::{
    entities::{group_members, groups, prelude::*},
    error::{AppError, AppResult},
};

/// Load a group by id.
///
/// # Errors
///
/// `NotFound` if no group has that id.
pub async fn require_group<C: ConnectionTrait>(db: &C, group_id: Uuid) -> AppResult<groups::Model> {
    Groups::find_by_id(group_id)
        .one(db)
        .await?
        .ok_or_else(|| AppError::NotFound("group not found".into()))
}

/// Load a group that may still be modified. Use before any write.
///
/// # Errors
///
/// - `NotFound` if no group has that id
/// - `Conflict` if the group is archived
pub async fn require_writable_group<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
) -> AppResult<groups::Model> {
    let group = require_group(db, group_id).await?;
    if group.archived_at.is_some() {
        return Err(AppError::Conflict("this group is archived".into()));
    }
    Ok(group)
}

/// The caller's current membership row in the group.
///
/// Only checks membership; assumes the group exists. Callers that need a
/// `NotFound` for a missing group use [`require_member_of`] instead.
///
/// # Errors
///
/// `Forbidden` if `user_id` is not a current member (never joined, or left).
pub async fn require_active_member<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
    user_id: Uuid,
) -> AppResult<group_members::Model> {
    GroupMembers::find_by_id((group_id, user_id))
        .filter(group_members::Column::LeftAt.is_null())
        .one(db)
        .await?
        .ok_or_else(|| AppError::Forbidden("you are not a member of this group".into()))
}

/// Load the group and the caller's current membership in it, checking in
/// the order that produces the right error for the client.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `user_id` is not a current member
pub async fn require_member_of<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
    user_id: Uuid,
) -> AppResult<(groups::Model, group_members::Model)> {
    let group = require_group(db, group_id).await?;
    let member = require_active_member(db, group_id, user_id).await?;
    Ok((group, member))
}

/// Ids of everyone currently in the group (members who left are excluded).
/// Used to validate that payers, split participants, and payment parties
/// belong to the group.
///
/// # Errors
///
/// Database errors only.
pub async fn active_member_ids<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
) -> AppResult<HashSet<Uuid>> {
    Ok(GroupMembers::find()
        .filter(group_members::Column::GroupId.eq(group_id))
        .filter(group_members::Column::LeftAt.is_null())
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.user_id)
        .collect())
}
