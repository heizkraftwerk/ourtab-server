use sea_orm_migration::{prelude::*, schema::*};

use crate::{
    m20260909_123437_create_expenses::Expenses, m20260909_124403_create_categories::Categories,
};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_124404_create_expense_categories"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Many-to-many between expenses and categories. The application
        // ensures both sides belong to the same group.
        manager
            .create_table(
                Table::create()
                    .table(ExpenseCategories::Table)
                    .if_not_exists()
                    .col(uuid(ExpenseCategories::ExpenseId))
                    .col(uuid(ExpenseCategories::CategoryId))
                    .primary_key(
                        Index::create()
                            .col(ExpenseCategories::ExpenseId)
                            .col(ExpenseCategories::CategoryId),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_expense_categories_expense_id")
                            .from(ExpenseCategories::Table, ExpenseCategories::ExpenseId)
                            .to(Expenses::Table, Expenses::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_expense_categories_category_id")
                            .from(ExpenseCategories::Table, ExpenseCategories::CategoryId)
                            .to(Categories::Table, Categories::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_expense_categories_category_id")
                    .table(ExpenseCategories::Table)
                    .col(ExpenseCategories::CategoryId)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(ExpenseCategories::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
pub enum ExpenseCategories {
    Table,
    ExpenseId,
    CategoryId,
}
