use sea_orm_migration::{prelude::*, schema::*};

use crate::{m20260909_091320_create_users::Users, m20260909_123434_create_groups::Groups};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_123440_create_group_balances"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Materialized pairwise balances, one signed row per pair that has
        // transacted: positive means user_a owes user_b. Maintained in the
        // same transaction as every expense/payment write; fully recomputable
        // from the ledger.
        manager
            .create_table(
                Table::create()
                    .table(GroupBalances::Table)
                    .if_not_exists()
                    .col(uuid(GroupBalances::GroupId))
                    .col(uuid(GroupBalances::UserAId))
                    .col(uuid(GroupBalances::UserBId))
                    .col(big_integer(GroupBalances::AmountMinor).default(0))
                    .col(timestamp_with_time_zone_default_now(
                        GroupBalances::UpdatedAt,
                    ))
                    .primary_key(
                        Index::create()
                            .col(GroupBalances::GroupId)
                            .col(GroupBalances::UserAId)
                            .col(GroupBalances::UserBId),
                    )
                    .check(Expr::col(GroupBalances::UserAId).lt(Expr::col(GroupBalances::UserBId)))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_group_balances_group_id")
                            .from(GroupBalances::Table, GroupBalances::GroupId)
                            .to(Groups::Table, Groups::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_group_balances_user_a_id")
                            .from(GroupBalances::Table, GroupBalances::UserAId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_group_balances_user_b_id")
                            .from(GroupBalances::Table, GroupBalances::UserBId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;

        // "My balances" from either side of the pair.
        manager
            .create_index(
                Index::create()
                    .name("idx_group_balances_user_b_id")
                    .table(GroupBalances::Table)
                    .col(GroupBalances::GroupId)
                    .col(GroupBalances::UserBId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(GroupBalances::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
pub enum GroupBalances {
    Table,
    GroupId,
    UserAId,
    UserBId,
    AmountMinor,
    UpdatedAt,
}
