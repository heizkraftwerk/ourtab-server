//! The append-only group feed.

use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DbErr,
    EntityTrait, QueryFilter, QueryOrder, QuerySelect,
};
use uuid::Uuid;

use crate::{
    entities::{group_activity, prelude::*, sea_orm_active_enums::ActivityKind},
    error::AppResult,
};

use super::membership;

const MAX_PAGE_SIZE: usize = 200;

/// Append one entry to a group's activity feed.
///
/// `subject_id` is the expense, payment, or user the entry is about, and
/// `data` is a JSON snapshot (typically `{"before": ..}`, `{"after": ..}`,
/// or both) so the entry stays meaningful after the subject is edited or
/// soft-deleted. Call inside the transaction of the change being recorded.
///
/// # Errors
///
/// Database errors only.
pub async fn record<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
    actor_id: Uuid,
    kind: ActivityKind,
    subject_id: Option<Uuid>,
    data: serde_json::Value,
) -> Result<group_activity::Model, DbErr> {
    group_activity::ActiveModel {
        id: Set(Uuid::now_v7()),
        group_id: Set(group_id),
        actor_id: Set(actor_id),
        kind: Set(kind),
        subject_id: Set(subject_id),
        data: Set(data),
        created_at: Set(Utc::now().into()),
    }
    .insert(db)
    .await
}

/// Keyset cursor: the `(created_at, id)` of the last entry seen.
#[derive(Debug, Clone, Copy)]
pub struct ActivityCursor {
    pub created_at: DateTime<FixedOffset>,
    pub id: Uuid,
}

/// A page of the group's feed, newest first.
///
/// Pagination is keyset on `(created_at, id)`: pass the last entry of the
/// previous page as `cursor` to get the next one. `limit` is clamped to
/// 1..=MAX_PAGE_SIZE(200).
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a current member
pub async fn list<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    group_id: Uuid,
    cursor: Option<ActivityCursor>,
    limit: u64,
) -> AppResult<Vec<group_activity::Model>> {
    membership::require_member_of(db, group_id, actor).await?;
    let mut query = GroupActivity::find().filter(group_activity::Column::GroupId.eq(group_id));
    if let Some(c) = cursor {
        query = query.filter(
            Condition::any()
                .add(group_activity::Column::CreatedAt.lt(c.created_at))
                .add(
                    Condition::all()
                        .add(group_activity::Column::CreatedAt.eq(c.created_at))
                        .add(group_activity::Column::Id.lt(c.id)),
                ),
        );
    }
    Ok(query
        .order_by_desc(group_activity::Column::CreatedAt)
        .order_by_desc(group_activity::Column::Id)
        .limit(limit.clamp(1, MAX_PAGE_SIZE as u64))
        .all(db)
        .await?)
}
