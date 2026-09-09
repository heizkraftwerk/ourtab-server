//! ourtab-server: backend for a multi-user expense tracking and splitting app.

pub mod auth;
pub mod config;
pub mod entities;
pub mod error;
pub mod extract;
pub mod routes;
pub mod services;
pub mod state;

use anyhow::Context;
use sea_orm::{ConnectOptions, Database, DatabaseConnection};

use crate::config::Config;

/// Open the database connection pool described by `config`.
pub async fn connect_db(config: &Config) -> anyhow::Result<DatabaseConnection> {
    let mut options = ConnectOptions::new(config.database_url.clone());
    options.sqlx_logging(false);
    Database::connect(options)
        .await
        .context("failed to connect to the database")
}
