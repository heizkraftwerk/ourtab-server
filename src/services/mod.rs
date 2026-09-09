//! Domain logic. Handlers translate HTTP into these calls and back; the
//! services own validation, authorization, transactions, balance
//! maintenance, and the activity feed.
//!
//! Every write that touches money runs in one transaction that also updates
//! `group_balances` and appends to `group_activity`.

pub mod activity;
pub mod balances;
pub mod categories;
pub mod expenses;
pub mod friends;
pub mod groups;
pub mod membership;
pub mod payments;
pub mod split;
