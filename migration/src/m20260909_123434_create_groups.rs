use sea_orm_migration::{prelude::*, schema::*};

use crate::m20260909_091320_create_users::Users;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_123434_create_groups"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Groups::Table)
                    .if_not_exists()
                    .col(pk_uuid(Groups::Id))
                    .col(string_len(Groups::Name, 100))
                    // ISO 4217 code. One currency per group; every expense and
                    // payment in the group is denominated in it.
                    .col(char_len(Groups::Currency, 3))
                    .col(uuid(Groups::CreatedById))
                    .col(timestamp_with_time_zone_default_now(Groups::CreatedAt))
                    .col(timestamp_with_time_zone_default_now(Groups::UpdatedAt))
                    .col(timestamp_with_time_zone_null(Groups::ArchivedAt))
                    .check(Expr::cust("currency ~ '^[A-Z]{3}$'"))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_groups_created_by_id")
                            .from(Groups::Table, Groups::CreatedById)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Groups::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
pub enum Groups {
    Table,
    Id,
    Name,
    Currency,
    CreatedById,
    CreatedAt,
    UpdatedAt,
    ArchivedAt,
}
