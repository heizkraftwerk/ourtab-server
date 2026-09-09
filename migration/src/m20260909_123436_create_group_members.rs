use sea_orm_migration::{prelude::*, schema::*};

use crate::{m20260909_091320_create_users::Users, m20260909_123434_create_groups::Groups};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_123436_create_group_members"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_type(
                extension::postgres::Type::create()
                    .as_enum(GroupMemberRole::Enum)
                    .values([GroupMemberRole::Owner, GroupMemberRole::Member])
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(GroupMembers::Table)
                    .if_not_exists()
                    .col(uuid(GroupMembers::GroupId))
                    .col(uuid(GroupMembers::UserId))
                    .col(enumeration(
                        GroupMembers::Role,
                        GroupMemberRole::Enum,
                        [GroupMemberRole::Owner, GroupMemberRole::Member],
                    ))
                    .col(timestamp_with_time_zone_default_now(GroupMembers::JoinedAt))
                    // Membership history is kept: leaving sets left_at.
                    .col(timestamp_with_time_zone_null(GroupMembers::LeftAt))
                    .primary_key(
                        Index::create()
                            .col(GroupMembers::GroupId)
                            .col(GroupMembers::UserId),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_group_members_group_id")
                            .from(GroupMembers::Table, GroupMembers::GroupId)
                            .to(Groups::Table, Groups::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_group_members_user_id")
                            .from(GroupMembers::Table, GroupMembers::UserId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_group_members_user_id")
                    .table(GroupMembers::Table)
                    .col(GroupMembers::UserId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(GroupMembers::Table).to_owned())
            .await?;
        manager
            .drop_type(
                extension::postgres::Type::drop()
                    .name(GroupMemberRole::Enum)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
pub enum GroupMembers {
    Table,
    GroupId,
    UserId,
    Role,
    JoinedAt,
    LeftAt,
}

#[derive(DeriveIden)]
pub enum GroupMemberRole {
    #[sea_orm(iden = "group_member_role")]
    Enum,
    Owner,
    Member,
}
