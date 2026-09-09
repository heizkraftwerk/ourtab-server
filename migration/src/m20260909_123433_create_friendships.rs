use sea_orm_migration::{prelude::*, schema::*};

use crate::m20260909_091320_create_users::Users;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_123433_create_friendships"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_type(
                extension::postgres::Type::create()
                    .as_enum(FriendshipStatus::Enum)
                    .values([FriendshipStatus::Pending, FriendshipStatus::Accepted])
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(Friendships::Table)
                    .if_not_exists()
                    .col(pk_uuid(Friendships::Id))
                    // The pair is stored ordered (a < b) so it can only exist once.
                    .col(uuid(Friendships::UserAId))
                    .col(uuid(Friendships::UserBId))
                    .col(uuid(Friendships::RequestedById))
                    .col(enumeration(
                        Friendships::Status,
                        FriendshipStatus::Enum,
                        [FriendshipStatus::Pending, FriendshipStatus::Accepted],
                    ))
                    .col(timestamp_with_time_zone_default_now(Friendships::CreatedAt))
                    .col(timestamp_with_time_zone_null(Friendships::AcceptedAt))
                    .check(Expr::col(Friendships::UserAId).lt(Expr::col(Friendships::UserBId)))
                    .check(
                        Expr::col(Friendships::RequestedById)
                            .eq(Expr::col(Friendships::UserAId))
                            .or(Expr::col(Friendships::RequestedById)
                                .eq(Expr::col(Friendships::UserBId))),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_friendships_user_a_id")
                            .from(Friendships::Table, Friendships::UserAId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_friendships_user_b_id")
                            .from(Friendships::Table, Friendships::UserBId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_friendships_requested_by_id")
                            .from(Friendships::Table, Friendships::RequestedById)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("uq_friendships_pair")
                    .table(Friendships::Table)
                    .col(Friendships::UserAId)
                    .col(Friendships::UserBId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_friendships_user_b_id")
                    .table(Friendships::Table)
                    .col(Friendships::UserBId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Friendships::Table).to_owned())
            .await?;
        manager
            .drop_type(
                extension::postgres::Type::drop()
                    .name(FriendshipStatus::Enum)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
pub enum Friendships {
    Table,
    Id,
    UserAId,
    UserBId,
    RequestedById,
    Status,
    CreatedAt,
    AcceptedAt,
}

#[derive(DeriveIden)]
pub enum FriendshipStatus {
    #[sea_orm(iden = "friendship_status")]
    Enum,
    Pending,
    Accepted,
}
