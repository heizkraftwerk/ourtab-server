use sea_orm_migration::{prelude::*, schema::*};

use crate::{m20260909_091320_create_users::Users, m20260909_123434_create_groups::Groups};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_123439_create_payments"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Payments::Table)
                    .if_not_exists()
                    .col(pk_uuid(Payments::Id))
                    .col(uuid(Payments::GroupId))
                    // A settlement: from_user pays to_user, reducing what from owes to.
                    .col(uuid(Payments::FromUserId))
                    .col(uuid(Payments::ToUserId))
                    .col(big_integer(Payments::AmountMinor))
                    .col(date(Payments::PaidOn))
                    .col(text_null(Payments::Notes))
                    .col(uuid(Payments::CreatedById))
                    .col(timestamp_with_time_zone_default_now(Payments::CreatedAt))
                    .col(timestamp_with_time_zone_default_now(Payments::UpdatedAt))
                    .col(timestamp_with_time_zone_null(Payments::DeletedAt))
                    .check(Expr::col(Payments::AmountMinor).gt(0))
                    .check(Expr::col(Payments::FromUserId).ne(Expr::col(Payments::ToUserId)))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_payments_group_id")
                            .from(Payments::Table, Payments::GroupId)
                            .to(Groups::Table, Groups::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_payments_from_user_id")
                            .from(Payments::Table, Payments::FromUserId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_payments_to_user_id")
                            .from(Payments::Table, Payments::ToUserId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_payments_created_by_id")
                            .from(Payments::Table, Payments::CreatedById)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_payments_group_list ON payments \
                 (group_id, paid_on DESC, id DESC) WHERE deleted_at IS NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Payments::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
pub enum Payments {
    Table,
    Id,
    GroupId,
    FromUserId,
    ToUserId,
    AmountMinor,
    PaidOn,
    Notes,
    CreatedById,
    CreatedAt,
    UpdatedAt,
    DeletedAt,
}
