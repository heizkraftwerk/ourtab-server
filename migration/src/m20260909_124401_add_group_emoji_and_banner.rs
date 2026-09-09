use sea_orm_migration::{prelude::*, schema::*};

use crate::{m20260909_123434_create_groups::Groups, m20260909_124359_create_uploads::Uploads};

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260909_124401_add_group_emoji_and_banner"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Groups::Table)
                    // One emoji per group. Stored as text; the application
                    // validates it is a single grapheme cluster (ZWJ sequences
                    // and skin-tone modifiers can span several code points).
                    .add_column(string_len(GroupsExt::Emoji, 32).default("🧾"))
                    .add_column(uuid_null(GroupsExt::BannerUploadId))
                    .add_foreign_key(
                        TableForeignKey::new()
                            .name("fk_groups_banner_upload_id")
                            .from_tbl(Groups::Table)
                            .from_col(GroupsExt::BannerUploadId)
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
                    .table(Groups::Table)
                    .drop_foreign_key(Alias::new("fk_groups_banner_upload_id"))
                    .drop_column(GroupsExt::BannerUploadId)
                    .drop_column(GroupsExt::Emoji)
                    .to_owned(),
            )
            .await
    }
}

/// Columns added to `groups` by this migration.
#[derive(DeriveIden)]
pub enum GroupsExt {
    Emoji,
    BannerUploadId,
}
