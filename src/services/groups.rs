//! Groups and membership.

use std::collections::BTreeMap;

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, QueryFilter, QueryOrder, TransactionTrait,
};
use serde::Serialize;
use serde_json::json;
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

use crate::{
    entities::{
        expenses, group_balances, group_members, groups, payments,
        prelude::*,
        sea_orm_active_enums::{ActivityKind, GroupMemberRole},
        users,
    },
    error::{AppError, AppResult},
};

use super::{activity, balances, friends, membership};

pub const DEFAULT_EMOJI: &str = "🧾";
const MAX_GROUP_NAME_LENGTH: usize = 100;

#[derive(Debug, Clone)]
pub struct NewGroup {
    pub name: String,
    pub currency: String,
    pub emoji: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct GroupUpdate {
    pub name: Option<String>,
    pub emoji: Option<String>,
    /// Only allowed while the group has no expenses or payments.
    pub currency: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Member {
    pub membership: group_members::Model,
    pub user: users::Model,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupDetail {
    pub group: groups::Model,
    /// Current and former members; check `membership.left_at`.
    pub members: Vec<Member>,
    pub balances: Vec<group_balances::Model>,
    /// Net position per member: positive is owed, negative owes.
    pub net: BTreeMap<Uuid, i64>,
    pub suggested_settlements: Vec<balances::Transfer>,
}

/// Trim and check a group name: 1 to 100 characters.
///
/// # Errors
///
/// `Validation` if empty or too long after trimming.
pub fn validate_name(raw: &str) -> AppResult<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_GROUP_NAME_LENGTH {
        return Err(AppError::Validation(format!(
            "name must be between 1 and {} characters",
            MAX_GROUP_NAME_LENGTH
        )));
    }
    Ok(name.to_owned())
}

/// Normalize a currency code to upper case and check its shape: exactly
/// three ASCII letters. Whether it is a real ISO 4217 code is not checked.
///
/// # Errors
///
/// `Validation` if the shape is wrong.
pub fn validate_currency(raw: &str) -> AppResult<String> {
    let code = raw.trim().to_ascii_uppercase();
    if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(AppError::Validation(
            "currency must be a three-letter ISO 4217 code".into(),
        ));
    }
    Ok(code)
}

/// Check that the input is exactly one emoji.
///
/// "One emoji" is one extended grapheme cluster, so a flag, a skin-toned
/// hand, or a family sequence counts as one even though it spans several
/// code points. The value must also be non-ASCII and at most 32 characters,
/// which is the column width.
///
/// # Errors
///
/// `Validation` otherwise.
pub fn validate_emoji(raw: &str) -> AppResult<String> {
    let emoji = raw.trim();
    let mut graphemes = emoji.graphemes(true);
    let one = graphemes.next().is_some() && graphemes.next().is_none();
    if !one || emoji.is_ascii() || emoji.chars().count() > 32 {
        return Err(AppError::Validation("emoji must be a single emoji".into()));
    }
    Ok(emoji.to_owned())
}

/// Create a group with `actor` as its owner.
///
/// In one transaction: inserts the group, adds `actor` as an `Owner`
/// member, and records a `group_created` feed entry. A missing or blank
/// emoji falls back to [`DEFAULT_EMOJI`].
///
/// # Errors
///
/// `Validation` if the name, currency, or emoji is invalid.
pub async fn create(
    db: &DatabaseConnection,
    actor: Uuid,
    input: NewGroup,
) -> AppResult<groups::Model> {
    let name = validate_name(&input.name)?;
    let currency = validate_currency(&input.currency)?;
    let emoji = match input.emoji.as_deref().map(str::trim) {
        Some("") | None => DEFAULT_EMOJI.to_owned(),
        Some(e) => validate_emoji(e)?,
    };

    let txn = db.begin().await?;
    let now = Utc::now();
    let group = groups::ActiveModel {
        id: Set(Uuid::now_v7()),
        name: Set(name),
        currency: Set(currency),
        emoji: Set(emoji),
        banner_upload_id: Set(None),
        created_by_id: Set(actor),
        created_at: Set(now.into()),
        updated_at: Set(now.into()),
        archived_at: Set(None),
    }
    .insert(&txn)
    .await?;
    group_members::ActiveModel {
        group_id: Set(group.id),
        user_id: Set(actor),
        role: Set(GroupMemberRole::Owner),
        joined_at: Set(now.into()),
        left_at: Set(None),
    }
    .insert(&txn)
    .await?;
    activity::record(
        &txn,
        group.id,
        actor,
        ActivityKind::GroupCreated,
        None,
        json!({ "group": group }),
    )
    .await?;
    txn.commit().await?;
    Ok(group)
}

/// The groups `actor` is currently a member of, newest first. Groups the
/// person has left are not included; archived groups are.
///
/// # Errors
///
/// Database errors only.
pub async fn list_for_user<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
) -> AppResult<Vec<groups::Model>> {
    let memberships = GroupMembers::find()
        .filter(group_members::Column::UserId.eq(actor))
        .filter(group_members::Column::LeftAt.is_null())
        .all(db)
        .await?;
    let ids: Vec<Uuid> = memberships.iter().map(|m| m.group_id).collect();
    Ok(Groups::find()
        .filter(groups::Column::Id.is_in(ids))
        .order_by_desc(groups::Column::CreatedAt)
        .all(db)
        .await?)
}

/// The group page in one call: the group, every membership row ever (check
/// `left_at` to tell current from former members) with its user, the
/// non-zero pairwise balances, each member's net position, and a
/// fewest-transfers settlement suggestion.
///
/// Reads only `group_balances`, never the ledger, so cost does not grow
/// with the group's history.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a current member
pub async fn detail<C: ConnectionTrait>(
    db: &C,
    actor: Uuid,
    group_id: Uuid,
) -> AppResult<GroupDetail> {
    let (group, _) = membership::require_member_of(db, group_id, actor).await?;
    let rows = GroupMembers::find()
        .filter(group_members::Column::GroupId.eq(group_id))
        .find_also_related(Users)
        .all(db)
        .await?;
    let members = rows
        .into_iter()
        .filter_map(|(membership, user)| user.map(|user| Member { membership, user }))
        .collect();
    let balances = balances::for_group(db, group_id).await?;
    let net = balances::net_positions(&balances);
    let suggested_settlements = balances::suggest_settlements(&net);
    Ok(GroupDetail {
        group,
        members,
        balances,
        net,
        suggested_settlements,
    })
}

/// Change a group's name, emoji, and/or currency. Fields left as `None`
/// are untouched.
///
/// Any current member may change the name and emoji. The currency can only
/// be changed by an owner and only while the group has no expenses or
/// payments (deleted ones included), because balances are denominated in
/// it.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a member, or is not an owner and tries
///   to change the currency
/// - `Conflict` if the group is archived, or the currency is changed after
///   the ledger has entries
/// - `Validation` for an invalid name, emoji, or currency
pub async fn update(
    db: &DatabaseConnection,
    actor: Uuid,
    group_id: Uuid,
    input: GroupUpdate,
) -> AppResult<groups::Model> {
    let txn = db.begin().await?;
    let (group, member) = membership::require_member_of(&txn, group_id, actor).await?;
    if group.archived_at.is_some() {
        return Err(AppError::Conflict("this group is archived".into()));
    }
    let mut active: groups::ActiveModel = group.into();
    if let Some(name) = input.name {
        active.name = Set(validate_name(&name)?);
    }
    if let Some(emoji) = input.emoji {
        active.emoji = Set(validate_emoji(&emoji)?);
    }
    if let Some(currency) = input.currency {
        if member.role != GroupMemberRole::Owner {
            return Err(AppError::Forbidden(
                "only an owner can change the currency".into(),
            ));
        }
        if has_ledger_entries(&txn, group_id).await? {
            return Err(AppError::Conflict(
                "the currency cannot change once expenses exist".into(),
            ));
        }
        active.currency = Set(validate_currency(&currency)?);
    }
    active.updated_at = Set(Utc::now().into());
    let group = active.update(&txn).await?;
    txn.commit().await?;
    Ok(group)
}

/// Whether any expense or payment, deleted or not, was ever recorded in the
/// group. Used to lock the currency.
///
/// # Errors
///
/// Database errors only.
async fn has_ledger_entries<C: ConnectionTrait>(db: &C, group_id: Uuid) -> AppResult<bool> {
    let expense = Expenses::find()
        .filter(expenses::Column::GroupId.eq(group_id))
        .one(db)
        .await?;
    if expense.is_some() {
        return Ok(true);
    }
    Ok(Payments::find()
        .filter(payments::Column::GroupId.eq(group_id))
        .one(db)
        .await?
        .is_some())
}

/// Add `user_id` to the group as a `Member`.
///
/// `actor` must be a current member and, unless adding themselves,
/// an accepted friend of `user_id`: friendships gate who you can add, not
/// who can be in a group. Someone who left earlier is reactivated on their
/// existing row (with a fresh `joined_at` and `Member` role) rather than
/// duplicated. Records a `member_added` feed entry. Runs in one transaction.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a member, or is not friends with
///   `user_id`
/// - `Conflict` if the group is archived or `user_id` is already a current
///   member
pub async fn add_member(
    db: &DatabaseConnection,
    actor: Uuid,
    group_id: Uuid,
    user_id: Uuid,
) -> AppResult<group_members::Model> {
    let txn = db.begin().await?;
    membership::require_member_of(&txn, group_id, actor).await?;
    membership::require_writable_group(&txn, group_id).await?;
    if user_id != actor && !friends::are_friends(&txn, actor, user_id).await? {
        return Err(AppError::Forbidden(
            "you can only add people from your friends list".into(),
        ));
    }
    let now = Utc::now();
    let member = match GroupMembers::find_by_id((group_id, user_id))
        .one(&txn)
        .await?
    {
        Some(existing) if existing.left_at.is_none() => {
            return Err(AppError::Conflict("already a member of this group".into()));
        }
        Some(former) => {
            let mut active: group_members::ActiveModel = former.into();
            active.left_at = Set(None);
            active.joined_at = Set(now.into());
            active.role = Set(GroupMemberRole::Member);
            active.update(&txn).await?
        }
        None => {
            group_members::ActiveModel {
                group_id: Set(group_id),
                user_id: Set(user_id),
                role: Set(GroupMemberRole::Member),
                joined_at: Set(now.into()),
                left_at: Set(None),
            }
            .insert(&txn)
            .await?
        }
    };
    activity::record(
        &txn,
        group_id,
        actor,
        ActivityKind::MemberAdded,
        Some(user_id),
        json!({ "user_id": user_id }),
    )
    .await?;
    txn.commit().await?;
    Ok(member)
}

/// Remove `actor` from the group.
///
/// The membership row is kept with `left_at` set, because the ledger still
/// references the person. Leaving requires that every balance involving
/// `actor` is zero, and an owner cannot leave other members behind unless
/// another owner remains. Records a `member_left` feed entry. Runs in one
/// transaction.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a current member
/// - `Conflict` if `actor` still owes or is owed money, or is the last owner
///   of a group that still has other members
pub async fn leave(db: &DatabaseConnection, actor: Uuid, group_id: Uuid) -> AppResult<()> {
    let txn = db.begin().await?;
    let (_, member) = membership::require_member_of(&txn, group_id, actor).await?;

    let owes_or_is_owed = balances::for_group(&txn, group_id)
        .await?
        .iter()
        .any(|b| b.user_a_id == actor || b.user_b_id == actor);
    if owes_or_is_owed {
        return Err(AppError::Conflict(
            "settle your balance before leaving the group".into(),
        ));
    }
    if member.role == GroupMemberRole::Owner {
        let others = GroupMembers::find()
            .filter(group_members::Column::GroupId.eq(group_id))
            .filter(group_members::Column::LeftAt.is_null())
            .filter(group_members::Column::UserId.ne(actor))
            .all(&txn)
            .await?;
        let another_owner = others.iter().any(|m| m.role == GroupMemberRole::Owner);
        if !others.is_empty() && !another_owner {
            return Err(AppError::Conflict(
                "make someone else an owner before leaving".into(),
            ));
        }
    }

    let mut active: group_members::ActiveModel = member.into();
    active.left_at = Set(Some(Utc::now().into()));
    active.update(&txn).await?;
    activity::record(
        &txn,
        group_id,
        actor,
        ActivityKind::MemberLeft,
        Some(actor),
        json!({ "user_id": actor }),
    )
    .await?;
    txn.commit().await?;
    Ok(())
}

/// Mark the group archived. Archived groups are read-only: every write
/// service refuses them with `Conflict`. Archiving an already archived
/// group is a no-op that returns the group.
///
/// # Errors
///
/// - `NotFound` if the group does not exist
/// - `Forbidden` if `actor` is not a member, or not an owner
pub async fn archive(
    db: &DatabaseConnection,
    actor: Uuid,
    group_id: Uuid,
) -> AppResult<groups::Model> {
    let (group, member) = membership::require_member_of(db, group_id, actor).await?;
    if member.role != GroupMemberRole::Owner {
        return Err(AppError::Forbidden(
            "only an owner can archive a group".into(),
        ));
    }
    if group.archived_at.is_some() {
        return Ok(group);
    }
    let mut active: groups::ActiveModel = group.into();
    let now = Utc::now();
    active.archived_at = Set(Some(now.into()));
    active.updated_at = Set(now.into());
    Ok(active.update(db).await?)
}
