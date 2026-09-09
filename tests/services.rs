//! Service-layer integration tests against the database in `DATABASE_URL`.
//! One scenario walks a group through friends, membership, categories,
//! expenses, edits, a settle-up, leaving, deleting, and a balance rebuild.

use chrono::{NaiveDate, Utc};
use migration::{Migrator, MigratorTrait};
use ourtab_server::{
    config::Config,
    entities::{sea_orm_active_enums::FriendshipStatus, users},
    error::AppError,
    services::{
        activity, balances, categories, expenses,
        expenses::{ExpenseCursor, ExpenseInput},
        friends, groups,
        groups::{GroupUpdate, NewGroup},
        payments,
        payments::PaymentInput,
        split::SplitSpec,
    },
};
use rust_decimal::Decimal;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, DatabaseConnection};
use uuid::Uuid;

async fn db() -> DatabaseConnection {
    dotenvy::dotenv().ok();
    let config = Config::from_env().expect("config");
    let db = ourtab_server::connect_db(&config).await.expect("db");
    Migrator::up(&db, None).await.expect("migrations");
    db
}

async fn user(db: &DatabaseConnection, name: &str) -> Uuid {
    let now = Utc::now();
    users::ActiveModel {
        id: Set(Uuid::now_v7()),
        email: Set(format!("{name}-{}@example.com", Uuid::new_v4())),
        display_name: Set(name.to_owned()),
        password_hash: Set("not-a-real-hash".to_owned()),
        avatar_upload_id: Set(None),
        created_at: Set(now.into()),
        updated_at: Set(now.into()),
    }
    .insert(db)
    .await
    .expect("insert user")
    .id
}

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 9, d).unwrap()
}

/// Balance rows as `(a, b, amount)` sorted, for easy comparison.
async fn balance_rows(db: &DatabaseConnection, group_id: Uuid) -> Vec<(Uuid, Uuid, i64)> {
    let mut rows: Vec<_> = balances::for_group(db, group_id)
        .await
        .unwrap()
        .into_iter()
        .map(|b| (b.user_a_id, b.user_b_id, b.amount_minor))
        .collect();
    rows.sort();
    rows
}

/// What `debtor` owes `creditor` according to the balances (negative if
/// it is the other way round).
fn owes(rows: &[(Uuid, Uuid, i64)], debtor: Uuid, creditor: Uuid) -> i64 {
    rows.iter()
        .find_map(|(a, b, amount)| {
            if (*a, *b) == (debtor, creditor) {
                Some(*amount)
            } else if (*a, *b) == (creditor, debtor) {
                Some(-*amount)
            } else {
                None
            }
        })
        .unwrap_or(0)
}

fn equal(users: &[Uuid]) -> SplitSpec {
    SplitSpec::Equal {
        users: users.to_vec(),
    }
}

fn expense(paid_by: Uuid, amount: i64, spent_on: NaiveDate, split: SplitSpec) -> ExpenseInput {
    ExpenseInput {
        description: "Dinner".into(),
        amount_minor: amount,
        paid_by_id: paid_by,
        spent_on,
        split,
        notes: None,
        category_ids: vec![],
    }
}

#[tokio::test]
async fn friends_groups_expenses_and_balances() {
    let db = db().await;
    let alice = user(&db, "alice").await;
    let bob = user(&db, "bob").await;
    let carol = user(&db, "carol").await;
    let dave = user(&db, "dave").await;

    // --- Friends -----------------------------------------------------------
    assert!(matches!(
        friends::request(&db, alice, alice).await,
        Err(AppError::Validation(_))
    ));
    let pending = friends::request(&db, alice, bob).await.unwrap();
    assert_eq!(pending.status, FriendshipStatus::Pending);
    assert!(matches!(
        friends::request(&db, alice, bob).await,
        Err(AppError::Conflict(_))
    ));
    // Bob asking Alice back accepts her request.
    let accepted = friends::request(&db, bob, alice).await.unwrap();
    assert_eq!(accepted.status, FriendshipStatus::Accepted);
    assert!(friends::are_friends(&db, bob, alice).await.unwrap());

    let req = friends::request(&db, alice, carol).await.unwrap();
    assert!(matches!(
        friends::accept(&db, alice, req.id).await,
        Err(AppError::Forbidden(_))
    ));
    friends::accept(&db, carol, req.id).await.unwrap();
    let overview = friends::overview(&db, alice).await.unwrap();
    assert_eq!(overview.friends.len(), 2);
    assert!(overview.incoming.is_empty() && overview.outgoing.is_empty());

    // --- Group -------------------------------------------------------------
    assert!(matches!(
        groups::create(
            &db,
            alice,
            NewGroup {
                name: "x".into(),
                currency: "EURO".into(),
                emoji: None
            }
        )
        .await,
        Err(AppError::Validation(_))
    ));
    assert!(matches!(
        groups::create(
            &db,
            alice,
            NewGroup {
                name: "x".into(),
                currency: "eur".into(),
                emoji: Some("ab".into())
            }
        )
        .await,
        Err(AppError::Validation(_))
    ));
    let group = groups::create(
        &db,
        alice,
        NewGroup {
            name: "  Trip  ".into(),
            currency: "eur".into(),
            emoji: Some("🏖️".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        (
            group.name.as_str(),
            group.currency.as_str(),
            group.emoji.as_str()
        ),
        ("Trip", "EUR", "🏖️")
    );
    let gid = group.id;

    // Bob is not friends with Carol, so he cannot add her; Alice can.
    assert!(matches!(
        groups::add_member(&db, bob, gid, carol).await,
        Err(AppError::Forbidden(_))
    ));
    groups::add_member(&db, alice, gid, bob).await.unwrap();
    groups::add_member(&db, alice, gid, carol).await.unwrap();
    assert!(matches!(
        groups::add_member(&db, alice, gid, bob).await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        groups::detail(&db, dave, gid).await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        groups::detail(&db, alice, Uuid::now_v7()).await,
        Err(AppError::NotFound(_))
    ));
    assert_eq!(groups::list_for_user(&db, bob).await.unwrap().len(), 1);

    // --- Categories --------------------------------------------------------
    let food = categories::create(&db, alice, gid, " Food ").await.unwrap();
    assert_eq!(food.name, "Food");
    assert!(matches!(
        categories::create(&db, bob, gid, "food").await,
        Err(AppError::Conflict(_))
    ));
    let other_group = groups::create(
        &db,
        dave,
        NewGroup {
            name: "Other".into(),
            currency: "USD".into(),
            emoji: None,
        },
    )
    .await
    .unwrap();
    let foreign = categories::create(&db, dave, other_group.id, "Food")
        .await
        .unwrap();

    // --- Expense: Alice pays 30.00, split three ways ------------------------
    let mut input = expense(alice, 3000, day(1), equal(&[alice, bob, carol]));
    input.category_ids = vec![foreign.id];
    assert!(matches!(
        expenses::create(&db, alice, gid, input.clone()).await,
        Err(AppError::Validation(_))
    ));
    input.category_ids = vec![food.id];
    let created = expenses::create(&db, alice, gid, input).await.unwrap();
    assert_eq!(created.splits.len(), 3);
    assert_eq!(
        created.splits.iter().map(|s| s.amount_minor).sum::<i64>(),
        3000
    );
    assert_eq!(created.categories[0].id, food.id);

    let rows = balance_rows(&db, gid).await;
    assert_eq!(owes(&rows, bob, alice), 1000);
    assert_eq!(owes(&rows, carol, alice), 1000);
    let detail = groups::detail(&db, bob, gid).await.unwrap();
    assert_eq!(detail.net[&alice], 2000);
    assert_eq!(detail.net[&bob], -1000);
    assert_eq!(detail.suggested_settlements.len(), 2);

    // Outsider in the split is rejected.
    assert!(matches!(
        expenses::create(
            &db,
            alice,
            gid,
            expense(alice, 100, day(1), equal(&[alice, dave]))
        )
        .await,
        Err(AppError::Validation(_))
    ));

    // --- Edit: Bob paid 30.01 after all, exact split ----------------------------
    let edited = expenses::update(
        &db,
        carol,
        created.expense.id,
        expense(
            bob,
            3001,
            day(2),
            SplitSpec::Exact {
                amounts: vec![(alice, 1001), (bob, 1000), (carol, 1000)],
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(edited.expense.paid_by_id, bob);
    assert!(
        edited.categories.is_empty(),
        "categories replaced by the edit"
    );
    let rows = balance_rows(&db, gid).await;
    assert_eq!(owes(&rows, alice, bob), 1001);
    assert_eq!(owes(&rows, carol, bob), 1000);
    assert_eq!(owes(&rows, carol, alice), 0);

    // --- Settle-up: Carol pays Bob 10.00 --------------------------------------
    let payment = payments::create(
        &db,
        carol,
        gid,
        PaymentInput {
            from_user_id: carol,
            to_user_id: bob,
            amount_minor: 1000,
            paid_on: day(3),
            notes: Some("  ".into()),
        },
    )
    .await
    .unwrap();
    assert!(payment.notes.is_none());
    let rows = balance_rows(&db, gid).await;
    assert_eq!(owes(&rows, carol, bob), 0);
    assert_eq!(owes(&rows, alice, bob), 1001);

    // --- Rebuild from the ledger matches the incremental balances --------------
    let incremental = balance_rows(&db, gid).await;
    balances::rebuild(&db, gid).await.unwrap();
    assert_eq!(balance_rows(&db, gid).await, incremental);

    // --- Leaving -----------------------------------------------------------
    assert!(matches!(
        groups::leave(&db, alice, gid).await,
        Err(AppError::Conflict(_))
    ));
    groups::leave(&db, carol, gid).await.unwrap();
    assert!(matches!(
        expenses::list(&db, carol, gid, None, 10).await,
        Err(AppError::Forbidden(_))
    ));
    // A former member is reactivated, not duplicated.
    groups::add_member(&db, alice, gid, carol).await.unwrap();
    let detail = groups::detail(&db, alice, gid).await.unwrap();
    assert_eq!(
        detail
            .members
            .iter()
            .filter(|m| m.membership.left_at.is_none())
            .count(),
        3
    );

    // --- Delete the expense: only the payment remains ---------------------------
    expenses::delete(&db, alice, created.expense.id)
        .await
        .unwrap();
    assert!(matches!(
        expenses::delete(&db, alice, created.expense.id).await,
        Err(AppError::Conflict(_))
    ));
    let rows = balance_rows(&db, gid).await;
    assert_eq!(
        owes(&rows, bob, carol),
        1000,
        "Bob now owes Carol her payment back"
    );
    let deleted = expenses::get(&db, alice, created.expense.id).await.unwrap();
    assert!(deleted.expense.deleted_at.is_some());
    assert!(
        expenses::list(&db, alice, gid, None, 10)
            .await
            .unwrap()
            .is_empty()
    );

    payments::delete(&db, bob, payment.id).await.unwrap();
    assert!(balance_rows(&db, gid).await.is_empty());

    // Owner cannot leave while others remain without another owner.
    assert!(matches!(
        groups::leave(&db, alice, gid).await,
        Err(AppError::Conflict(_))
    ));

    // --- Activity feed recorded everything -------------------------------------
    let feed = activity::list(&db, alice, gid, None, 50).await.unwrap();
    assert!(feed.len() >= 9, "got {} entries", feed.len());
    assert!(feed.windows(2).all(|w| w[0].created_at >= w[1].created_at));

    // --- Currency is locked once the ledger has entries, and archiving is final --
    assert!(matches!(
        groups::update(
            &db,
            alice,
            gid,
            GroupUpdate {
                currency: Some("USD".into()),
                ..Default::default()
            }
        )
        .await,
        Err(AppError::Conflict(_))
    ));
    let renamed = groups::update(
        &db,
        bob,
        gid,
        GroupUpdate {
            name: Some("Trip 2026".into()),
            emoji: Some("✈️".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        (renamed.name.as_str(), renamed.emoji.as_str()),
        ("Trip 2026", "✈️")
    );
    assert!(matches!(
        groups::archive(&db, bob, gid).await,
        Err(AppError::Forbidden(_))
    ));
    groups::archive(&db, alice, gid).await.unwrap();
    assert!(matches!(
        expenses::create(
            &db,
            alice,
            gid,
            expense(alice, 100, day(4), equal(&[alice, bob]))
        )
        .await,
        Err(AppError::Conflict(_))
    ));
}

#[tokio::test]
async fn expense_list_paginates_by_date_then_id() {
    let db = db().await;
    let alice = user(&db, "alice").await;
    let group = groups::create(
        &db,
        alice,
        NewGroup {
            name: "Solo".into(),
            currency: "EUR".into(),
            emoji: None,
        },
    )
    .await
    .unwrap();
    let gid = group.id;

    // Five expenses: two on the 5th, three on the 3rd.
    for d in [5, 5, 3, 3, 3] {
        let spec = SplitSpec::Shares {
            shares: vec![(alice, Decimal::from(1))],
        };
        expenses::create(&db, alice, gid, expense(alice, 100, day(d), spec))
            .await
            .unwrap();
    }

    let page1 = expenses::list(&db, alice, gid, None, 3).await.unwrap();
    assert_eq!(page1.len(), 3);
    let last = &page1[2].expense;
    let page2 = expenses::list(
        &db,
        alice,
        gid,
        Some(ExpenseCursor {
            spent_on: last.spent_on,
            id: last.id,
        }),
        3,
    )
    .await
    .unwrap();
    assert_eq!(page2.len(), 2);

    let all: Vec<_> = page1
        .iter()
        .chain(&page2)
        .map(|e| (e.expense.spent_on, e.expense.id))
        .collect();
    let mut sorted = all.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(
        all, sorted,
        "pages are contiguous and ordered by (spent_on, id) desc"
    );
    let mut unique = all.clone();
    unique.dedup();
    assert_eq!(unique.len(), 5, "no expense appears twice");
}
