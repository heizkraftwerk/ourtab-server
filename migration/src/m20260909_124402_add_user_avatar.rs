use sea_orm_migration::{prelude::*, schema::*};

use crate::{m20260909_091320_create_users::Users, m20260909_124359_create_uploads::Uploads};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_124402_add_user_avatar"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Users::Table)
                    .add_column(uuid_null(UsersExt::AvatarUploadId))
                    .add_foreign_key(
                        TableForeignKey::new()
                            .name("fk_users_avatar_upload_id")
                            .from_tbl(Users::Table)
                            .from_col(UsersExt::AvatarUploadId)
                            .to_tbl(Uploads::Table)
                            .to_col(Uploads::Id)
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Users::Table)
                    .drop_foreign_key(Alias::new("fk_users_avatar_upload_id"))
                    .drop_column(UsersExt::AvatarUploadId)
                    .to_owned(),
            )
            .await
    }
}

/// Columns added to `users` by this migration.
#[derive(DeriveIden)]
pub enum UsersExt {
    AvatarUploadId,
}
