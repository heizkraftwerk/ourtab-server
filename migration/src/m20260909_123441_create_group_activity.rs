use sea_orm_migration::{prelude::*, schema::*};

use crate::{m20260909_091320_create_users::Users, m20260909_123434_create_groups::Groups};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_123441_create_group_activity"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_type(
                extension::postgres::Type::create()
                    .as_enum(ActivityKind::Enum)
                    .values(ActivityKind::variants())
                    .to_owned(),
            )
            .await?;

        // Append-only feed and audit trail. `data` holds a JSON snapshot
        // (before/after for edits) so history survives in-place edits.
        manager
            .create_table(
                Table::create()
                    .table(GroupActivity::Table)
                    .if_not_exists()
                    .col(pk_uuid(GroupActivity::Id))
                    .col(uuid(GroupActivity::GroupId))
                    .col(uuid(GroupActivity::ActorId))
                    .col(enumeration(
                        GroupActivity::Kind,
                        ActivityKind::Enum,
                        ActivityKind::variants(),
                    ))
                    // The expense, payment, or user concerned. Deliberately not
                    // a foreign key: subjects may be soft-deleted.
                    .col(uuid_null(GroupActivity::SubjectId))
                    .col(json_binary(GroupActivity::Data))
                    .col(timestamp_with_time_zone_default_now(
                        GroupActivity::CreatedAt,
                    ))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_group_activity_group_id")
                            .from(GroupActivity::Table, GroupActivity::GroupId)
                            .to(Groups::Table, Groups::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_group_activity_actor_id")
                            .from(GroupActivity::Table, GroupActivity::ActorId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_group_activity_group_feed")
                    .table(GroupActivity::Table)
                    .col(GroupActivity::GroupId)
                    .col((GroupActivity::CreatedAt, IndexOrder::Desc))
                    .col((GroupActivity::Id, IndexOrder::Desc))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(GroupActivity::Table).to_owned())
            .await?;
        manager
            .drop_type(
                extension::postgres::Type::drop()
                    .name(ActivityKind::Enum)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
pub enum GroupActivity {
    Table,
    Id,
    GroupId,
    ActorId,
    Kind,
    SubjectId,
    Data,
    CreatedAt,
}

#[derive(DeriveIden, Clone, Copy)]
pub enum ActivityKind {
    #[sea_orm(iden = "activity_kind")]
    Enum,
    GroupCreated,
    MemberAdded,
    MemberLeft,
    ExpenseCreated,
    ExpenseUpdated,
    ExpenseDeleted,
    PaymentCreated,
    PaymentUpdated,
    PaymentDeleted,
}

impl ActivityKind {
    fn variants() -> [Self; 9] {
        [
            Self::GroupCreated,
            Self::MemberAdded,
            Self::MemberLeft,
            Self::ExpenseCreated,
            Self::ExpenseUpdated,
            Self::ExpenseDeleted,
            Self::PaymentCreated,
            Self::PaymentUpdated,
            Self::PaymentDeleted,
        ]
    }
}
