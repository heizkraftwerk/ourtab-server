pub use sea_orm_migration::prelude::*;

mod m20260909_091320_create_users;
mod m20260909_091321_create_sessions;
mod m20260909_123433_create_friendships;
mod m20260909_123434_create_groups;
mod m20260909_123436_create_group_members;
mod m20260909_123437_create_expenses;
mod m20260909_123438_create_expense_splits;
mod m20260909_123439_create_payments;
mod m20260909_123440_create_group_balances;
mod m20260909_123441_create_group_activity;
mod m20260909_124359_create_uploads;
mod m20260909_124401_add_group_emoji_and_banner;
mod m20260909_124402_add_user_avatar;
mod m20260909_124403_create_categories;
mod m20260909_124404_create_expense_categories;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20260909_091320_create_users::Migration),
            Box::new(m20260909_091321_create_sessions::Migration),
            Box::new(m20260909_123433_create_friendships::Migration),
            Box::new(m20260909_123434_create_groups::Migration),
            Box::new(m20260909_123436_create_group_members::Migration),
            Box::new(m20260909_123437_create_expenses::Migration),
            Box::new(m20260909_123438_create_expense_splits::Migration),
            Box::new(m20260909_123439_create_payments::Migration),
            Box::new(m20260909_123440_create_group_balances::Migration),
            Box::new(m20260909_123441_create_group_activity::Migration),
            Box::new(m20260909_124359_create_uploads::Migration),
            Box::new(m20260909_124401_add_group_emoji_and_banner::Migration),
            Box::new(m20260909_124402_add_user_avatar::Migration),
            Box::new(m20260909_124403_create_categories::Migration),
            Box::new(m20260909_124404_create_expense_categories::Migration),
        ]
    }
}
