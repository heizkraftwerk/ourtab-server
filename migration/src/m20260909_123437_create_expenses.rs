use sea_orm_migration::{prelude::*, schema::*};

use crate::{m20260909_091320_create_users::Users, m20260909_123434_create_groups::Groups};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_123437_create_expenses"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_type(
                extension::postgres::Type::create()
                    .as_enum(SplitMethod::Enum)
                    .values([
                        SplitMethod::Equal,
                        SplitMethod::Exact,
                        SplitMethod::Percent,
                        SplitMethod::Shares,
                    ])
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(Expenses::Table)
                    .if_not_exists()
                    .col(pk_uuid(Expenses::Id))
                    .col(uuid(Expenses::GroupId))
                    .col(string_len(Expenses::Description, 200))
                    // Minor units (cents) of the group currency.
                    .col(big_integer(Expenses::AmountMinor))
                    .col(uuid(Expenses::PaidById))
                    // The date the person picks, not when it was entered.
                    .col(date(Expenses::SpentOn))
                    .col(enumeration(
                        Expenses::SplitMethod,
                        SplitMethod::Enum,
                        [
                            SplitMethod::Equal,
                            SplitMethod::Exact,
                            SplitMethod::Percent,
                            SplitMethod::Shares,
                        ],
                    ))
                    .col(text_null(Expenses::Notes))
                    .col(uuid(Expenses::CreatedById))
                    .col(timestamp_with_time_zone_default_now(Expenses::CreatedAt))
                    .col(timestamp_with_time_zone_default_now(Expenses::UpdatedAt))
                    // Soft delete. History and the activity feed keep referencing the row.
                    .col(timestamp_with_time_zone_null(Expenses::DeletedAt))
                    .check(Expr::col(Expenses::AmountMinor).gt(0))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_expenses_group_id")
                            .from(Expenses::Table, Expenses::GroupId)
                            .to(Groups::Table, Groups::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_expenses_paid_by_id")
                            .from(Expenses::Table, Expenses::PaidById)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_expenses_created_by_id")
                            .from(Expenses::Table, Expenses::CreatedById)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;

        // Partial index for the expense list: keyset pagination on
        // (spent_on, id) within a group, deleted rows excluded so the index
        // never grows with what nobody lists. sea-query has no partial-index
        // support, hence raw SQL.
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_expenses_group_list ON expenses \
                 (group_id, spent_on DESC, id DESC) WHERE deleted_at IS NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Expenses::Table).to_owned())
            .await?;
        manager
            .drop_type(
                extension::postgres::Type::drop()
                    .name(SplitMethod::Enum)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
pub enum Expenses {
    Table,
    Id,
    GroupId,
    Description,
    AmountMinor,
    PaidById,
    SpentOn,
    SplitMethod,
    Notes,
    CreatedById,
    CreatedAt,
    UpdatedAt,
    DeletedAt,
}

#[derive(DeriveIden)]
pub enum SplitMethod {
    #[sea_orm(iden = "split_method")]
    Enum,
    Equal,
    Exact,
    Percent,
    Shares,
}
