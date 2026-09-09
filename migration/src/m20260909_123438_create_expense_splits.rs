use sea_orm_migration::{prelude::*, schema::*};

use crate::{m20260909_091320_create_users::Users, m20260909_123437_create_expenses::Expenses};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_123438_create_expense_splits"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ExpenseSplits::Table)
                    .if_not_exists()
                    .col(uuid(ExpenseSplits::ExpenseId))
                    .col(uuid(ExpenseSplits::UserId))
                    // Share owed by this user. The application guarantees the
                    // shares of an expense sum to its amount_minor.
                    .col(big_integer(ExpenseSplits::AmountMinor))
                    // The percent or share count as entered, so the form can be
                    // reopened as the user left it. Null for equal and exact.
                    .col(decimal_len_null(ExpenseSplits::Weight, 12, 4))
                    .primary_key(
                        Index::create()
                            .col(ExpenseSplits::ExpenseId)
                            .col(ExpenseSplits::UserId),
                    )
                    .check(Expr::col(ExpenseSplits::AmountMinor).gte(0))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_expense_splits_expense_id")
                            .from(ExpenseSplits::Table, ExpenseSplits::ExpenseId)
                            .to(Expenses::Table, Expenses::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_expense_splits_user_id")
                            .from(ExpenseSplits::Table, ExpenseSplits::UserId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_expense_splits_user_id")
                    .table(ExpenseSplits::Table)
                    .col(ExpenseSplits::UserId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(ExpenseSplits::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
pub enum ExpenseSplits {
    Table,
    ExpenseId,
    UserId,
    AmountMinor,
    Weight,
}
