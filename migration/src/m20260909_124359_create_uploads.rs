use sea_orm_migration::{prelude::*, schema::*};

use crate::m20260909_091320_create_users::Users;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_124359_create_uploads"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_type(
                extension::postgres::Type::create()
                    .as_enum(UploadKind::Enum)
                    .values([UploadKind::Avatar, UploadKind::GroupBanner])
                    .to_owned(),
            )
            .await?;

        // Metadata for user-uploaded images. The bytes live outside the
        // database under UPLOADS_DIR at `storage_key`; the row is what other
        // tables reference (users.avatar_upload_id, groups.banner_upload_id).
        manager
            .create_table(
                Table::create()
                    .table(Uploads::Table)
                    .if_not_exists()
                    .col(pk_uuid(Uploads::Id))
                    .col(uuid(Uploads::UploadedById))
                    .col(enumeration(
                        Uploads::Kind,
                        UploadKind::Enum,
                        [UploadKind::Avatar, UploadKind::GroupBanner],
                    ))
                    // Path relative to the uploads root, e.g. "avatars/<uuid>.webp".
                    .col(string_len_uniq(Uploads::StorageKey, 255))
                    .col(string_len(Uploads::MimeType, 100))
                    .col(big_integer(Uploads::SizeBytes))
                    .col(char_len(Uploads::Sha256, 64))
                    .col(integer_null(Uploads::Width))
                    .col(integer_null(Uploads::Height))
                    .col(timestamp_with_time_zone_default_now(Uploads::CreatedAt))
                    .check(Expr::col(Uploads::SizeBytes).gt(0))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_uploads_uploaded_by_id")
                            .from(Uploads::Table, Uploads::UploadedById)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Uploads::Table).to_owned())
            .await?;
        manager
            .drop_type(
                extension::postgres::Type::drop()
                    .name(UploadKind::Enum)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
pub enum Uploads {
    Table,
    Id,
    UploadedById,
    Kind,
    StorageKey,
    MimeType,
    SizeBytes,
    Sha256,
    Width,
    Height,
    CreatedAt,
}

#[derive(DeriveIden)]
pub enum UploadKind {
    #[sea_orm(iden = "upload_kind")]
    Enum,
    Avatar,
    GroupBanner,
}
