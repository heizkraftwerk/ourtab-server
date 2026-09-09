//! Friend requests and friendships. One row per pair, ordered `a < b`.

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait,
    DatabaseConnection, DbErr, EntityTrait, ModelTrait, QueryFilter, SqlErr,
};
use uuid::Uuid;

use crate::{
    entities::{friendships, prelude::*, sea_orm_active_enums::FriendshipStatus, users},
    error::{AppError, AppResult},
};

/// Order two ids so the smaller comes first, matching how friendship rows
/// are stored.
fn ordered(x: Uuid, y: Uuid) -> (Uuid, Uuid) {
    if x < y { (x, y) } else { (y, x) }
}

/// The friendship row between two people, whatever its status and whoever
/// asked, or `None` if there is none.
///
/// # Errors
///
/// Database errors only.
pub async fn find_pair<C: ConnectionTrait>(
    db: &C,
    x: Uuid,
    y: Uuid,
) -> Result<Option<friendships::Model>, DbErr> {
    let (a, b) = ordered(x, y);
    Friendships::find()
        .filter(friendships::Column::UserAId.eq(a))
        .filter(friendships::Column::UserBId.eq(b))
        .one(db)
        .await
}

/// Whether two people have an accepted friendship. A pending request does
/// not count.
///
/// # Errors
///
/// Database errors only.
pub async fn are_friends<C: ConnectionTrait>(db: &C, x: Uuid, y: Uuid) -> Result<bool, DbErr> {
    Ok(find_pair(db, x, y)
        .await?
        .is_some_and(|f| f.status == FriendshipStatus::Accepted))
}

/// Send a friend request from `actor` to `target`.
///
/// If `target` has already sent `actor` a request, that request is accepted
/// instead and the accepted row is returned, so two people who ask each
/// other end up friends without an extra step.
///
/// # Errors
///
/// - `Validation` if `actor` and `target` are the same person
/// - `NotFound` if `target` does not exist
/// - `Conflict` if they are already friends or `actor` already has an open
///   request to `target`
pub async fn request(
    db: &DatabaseConnection,
    actor: Uuid,
    target: Uuid,
) -> AppResult<friendships::Model> {
    if actor == target {
        return Err(AppError::Validation("you cannot add yourself".into()));
    }
    Users::find_by_id(target)
        .one(db)
        .await?
        .ok_or_else(|| AppError::NotFound("user not found".into()))?;

    if let Some(existing) = find_pair(db, actor, target).await? {
        return match existing.status {
            FriendshipStatus::Accepted => Err(AppError::Conflict("you are already friends".into())),
            FriendshipStatus::Pending if existing.requested_by_id == actor => {
                Err(AppError::Conflict("friend request already sent".into()))
            }
            FriendshipStatus::Pending => mark_accepted(db, existing).await,
        };
    }

    let (a, b) = ordered(actor, target);
    friendships::ActiveModel {
        id: Set(Uuid::now_v7()),
        user_a_id: Set(a),
        user_b_id: Set(b),
        requested_by_id: Set(actor),
        status: Set(FriendshipStatus::Pending),
        created_at: Set(Utc::now().into()),
        accepted_at: Set(None),
    }
    .insert(db)
    .await
    .map_err(|err| match err.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_)) => {
            AppError::Conflict("friend request already exists".into())
        }
        _ => err.into(),
    })
}

/// Accept a pending request that was sent to `actor`.
///
/// # Errors
///
/// - `NotFound` if the row does not exist or does not involve `actor`
/// - `Conflict` if the request was already accepted
/// - `Forbidden` if `actor` is the one who sent it
pub async fn accept(
    db: &DatabaseConnection,
    actor: Uuid,
    friendship_id: Uuid,
) -> AppResult<friendships::Model> {
    let row = require_own_friendship(db, actor, friendship_id).await?;
    if row.status == FriendshipStatus::Accepted {
        return Err(AppError::Conflict("you are already friends".into()));
    }
    if row.requested_by_id == actor {
        return Err(AppError::Forbidden(
            "you cannot accept your own request".into(),
        ));
    }
    mark_accepted(db, row).await
}

/// Mark a friendship row accepted and stamp `accepted_at`.
///
/// # Errors
///
/// Database errors only.
async fn mark_accepted<C: ConnectionTrait>(
    db: &C,
    row: friendships::Model,
) -> AppResult<friendships::Model> {
    let mut active: friendships::ActiveModel = row.into();
    active.status = Set(FriendshipStatus::Accepted);
    active.accepted_at = Set(Some(Utc::now().into()));
    Ok(active.update(db).await?)
}

/// Decline a pending request (from either side) or end an accepted
/// friendship. The row is hard-deleted: nothing references it, and deleting
/// lets the two people try again later.
///
/// # Errors
///
/// `NotFound` if the row does not exist or does not involve `actor`.
pub async fn remove(db: &DatabaseConnection, actor: Uuid, friendship_id: Uuid) -> AppResult<()> {
    let row = require_own_friendship(db, actor, friendship_id).await?;
    row.delete(db).await?;
    Ok(())
}

/// Load a friendship row that `actor` is one side of. A row involving other
/// people is reported as not found rather than forbidden, so ids cannot be
/// probed.
///
/// # Errors
///
/// `NotFound` if the row is missing or does not involve `actor`.
async fn require_own_friendship<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    friendship_id: Uuid,
) -> AppResult<friendships::Model> {
    let row = Friendships::find_by_id(friendship_id)
        .one(db)
        .await?
        .ok_or_else(|| AppError::NotFound("friend request not found".into()))?;
    if row.user_a_id != actor && row.user_b_id != actor {
        return Err(AppError::NotFound("friend request not found".into()));
    }
    Ok(row)
}

/// A friendship row paired with the other person.
#[derive(Debug, Clone)]
pub struct FriendEntry {
    pub friendship: friendships::Model,
    pub user: users::Model,
}

#[derive(Debug, Clone, Default)]
pub struct FriendsOverview {
    pub friends: Vec<FriendEntry>,
    /// Requests waiting for the caller's answer.
    pub incoming: Vec<FriendEntry>,
    /// Requests the caller sent that are still open.
    pub outgoing: Vec<FriendEntry>,
}

/// Everything about `actor`'s friendships in one call: accepted friends
/// (sorted by display name), requests waiting for `actor`'s answer, and
/// open requests `actor` sent. Each entry carries the other person's user
/// row.
///
/// # Errors
///
/// Database errors only.
pub async fn overview<C: ConnectionTrait>(db: &C, actor: Uuid) -> AppResult<FriendsOverview> {
    let rows = Friendships::find()
        .filter(
            Condition::any()
                .add(friendships::Column::UserAId.eq(actor))
                .add(friendships::Column::UserBId.eq(actor)),
        )
        .all(db)
        .await?;
    let other_ids: Vec<Uuid> = rows
        .iter()
        .map(|f| {
            if f.user_a_id == actor {
                f.user_b_id
            } else {
                f.user_a_id
            }
        })
        .collect();
    let users = Users::find()
        .filter(users::Column::Id.is_in(other_ids))
        .all(db)
        .await?;

    let mut out = FriendsOverview::default();
    for friendship in rows {
        let other = if friendship.user_a_id == actor {
            friendship.user_b_id
        } else {
            friendship.user_a_id
        };
        let Some(user) = users.iter().find(|u| u.id == other).cloned() else {
            continue;
        };
        let requested_by_me = friendship.requested_by_id == actor;
        let entry = FriendEntry { friendship, user };
        match (&entry.friendship.status, requested_by_me) {
            (FriendshipStatus::Accepted, _) => out.friends.push(entry),
            (FriendshipStatus::Pending, true) => out.outgoing.push(entry),
            (FriendshipStatus::Pending, false) => out.incoming.push(entry),
        }
    }
    out.friends
        .sort_by(|x, y| x.user.display_name.cmp(&y.user.display_name));
    Ok(out)
}
