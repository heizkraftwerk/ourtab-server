//! Pairwise balances: the deltas an expense or payment causes, applying them
//! to `group_balances`, rebuilding from the ledger, and turning balances into
//! net positions and settlement suggestions.

use std::collections::BTreeMap;

use chrono::Utc;
use sea_orm::{
    ActiveValue::Set,
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter,
    sea_query::{Alias, Expr, ExprTrait, OnConflict},
};
use serde::Serialize;
use uuid::Uuid;

use crate::entities::{expenses, group_balances, payments, prelude::*};

/// A change to one pair's balance. `a < b` always; a positive `delta` means
/// `a` owes `b` more than before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairDelta {
    pub a: Uuid,
    pub b: Uuid,
    pub delta: i64,
}

impl PairDelta {
    /// The same pair with the opposite sign: applying it undoes `self`.
    pub fn negated(self) -> Self {
        Self {
            delta: -self.delta,
            ..self
        }
    }
}

/// Build the [`PairDelta`] for "`debtor` owes `creditor` `amount` more".
///
/// Pairs are always stored with the smaller id as `a`, so when `debtor` is
/// the larger id the sign is flipped to keep the meaning. A negative
/// `amount` means the debtor owes less than before.
pub fn pair(debtor: Uuid, creditor: Uuid, amount: i64) -> PairDelta {
    if debtor < creditor {
        PairDelta {
            a: debtor,
            b: creditor,
            delta: amount,
        }
    } else {
        PairDelta {
            a: creditor,
            b: debtor,
            delta: -amount,
        }
    }
}

/// The balance changes caused by an expense that `payer` paid and that is
/// split into `shares`, given as `(user_id, amount_minor)` pairs.
///
/// Everyone in the split except the payer now owes the payer their share.
/// The payer's own share and zero shares produce no delta. Takes pairs
/// rather than a concrete type so both freshly computed shares and split
/// rows loaded from the database can be passed by mapping their fields.
pub fn expense_deltas(
    payer: Uuid,
    shares: impl IntoIterator<Item = (Uuid, i64)>,
) -> Vec<PairDelta> {
    shares
        .into_iter()
        .filter(|(user, amount)| *user != payer && *amount != 0)
        .map(|(user, amount)| pair(user, payer, amount))
        .collect()
}

/// The balance change caused by `from` paying `to` `amount_minor`: `from`
/// owes `to` that much less. A payment touches exactly one pair.
pub fn payment_delta(from: Uuid, to: Uuid, amount_minor: i64) -> PairDelta {
    pair(from, to, -amount_minor)
}

/// Reverse every delta. Applying `negate(deltas)` after `deltas` leaves the
/// balances unchanged; used to undo an expense or payment's effect.
pub fn negate(deltas: &[PairDelta]) -> Vec<PairDelta> {
    deltas.iter().map(|d| d.negated()).collect()
}

/// Sum deltas per pair and drop pairs that net to zero, so `apply` issues at
/// most one statement per pair. Output is ordered by `(a, b)`.
///
/// # Example
///
/// Editing an expense reverses its old deltas and applies the new ones in
/// one go. Pairs whose old and new deltas cancel disappear; the rest net out:
///
/// ```
/// use ourtab_server::services::balances::{merge, pair, PairDelta};
/// use uuid::Uuid;
///
/// let bob = Uuid::from_u128(1);
/// let carol = Uuid::from_u128(2);
/// let alice = Uuid::from_u128(3);
///
/// // Before the edit, Bob and Carol each owed Alice 10.00. Reverse that.
/// let reversed = [pair(bob, alice, -1000), pair(carol, alice, -1000)];
/// // After the edit, Bob owes Alice 12.00 and Carol still owes 10.00.
/// let fresh = [pair(bob, alice, 1200), pair(carol, alice, 1000)];
///
/// let merged = merge(reversed.into_iter().chain(fresh));
///
/// // Carol's pair nets to zero and is dropped; Bob's nets to +2.00.
/// assert_eq!(
///     merged,
///     vec![PairDelta { a: bob, b: alice, delta: 200 }]
/// );
/// ```
pub fn merge(deltas: impl IntoIterator<Item = PairDelta>) -> Vec<PairDelta> {
    let mut by_pair: BTreeMap<(Uuid, Uuid), i64> = BTreeMap::new();
    for d in deltas {
        *by_pair.entry((d.a, d.b)).or_default() += d.delta;
    }
    by_pair
        .into_iter()
        .filter(|(_, delta)| *delta != 0)
        .map(|((a, b), delta)| PairDelta { a, b, delta })
        .collect()
}

/// Add `deltas` to the group's stored balances.
///
/// Deltas are merged per pair first, then each pair is upserted into
/// `group_balances` with `amount_minor = amount_minor + delta`. Postgres row
/// locks serialize concurrent updates to the same pair, so two expenses
/// written at once cannot lose an update. Must be called inside the same
/// transaction as the ledger write it belongs to.
///
/// A pair whose balance returns to zero keeps its row with amount zero;
/// [`for_group`] filters those out.
///
/// # Errors
///
/// Database errors only.
pub async fn apply<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
    deltas: impl IntoIterator<Item = PairDelta>,
) -> Result<(), DbErr> {
    let now = Utc::now();
    for d in merge(deltas) {
        // The row we try to insert. For a pair with no balance yet this is
        // the whole story: the delta becomes the initial amount.
        let row = group_balances::ActiveModel {
            group_id: Set(group_id),
            user_a_id: Set(d.a),
            user_b_id: Set(d.b),
            amount_minor: Set(d.delta),
            updated_at: Set(now.into()),
        };
        // In Postgres' ON CONFLICT ... DO UPDATE, the table name refers to
        // the existing row and `excluded` to the row we tried to insert.
        let existing = |col| Expr::col((GroupBalances, col));
        let proposed = |col| Expr::col((Alias::new("excluded"), col));
        GroupBalances::insert(row)
            .on_conflict(
                // Conflict on the primary key: this pair already has a row.
                OnConflict::columns([
                    group_balances::Column::GroupId,
                    group_balances::Column::UserAId,
                    group_balances::Column::UserBId,
                ])
                // amount_minor = amount_minor + <delta we tried to insert>.
                // Done in SQL so concurrent updates to the same pair cannot
                // overwrite each other: the row lock serializes them.
                .value(
                    group_balances::Column::AmountMinor,
                    existing(group_balances::Column::AmountMinor)
                        .add(proposed(group_balances::Column::AmountMinor)),
                )
                // updated_at = now (the value we tried to insert).
                .value(
                    group_balances::Column::UpdatedAt,
                    proposed(group_balances::Column::UpdatedAt),
                )
                .to_owned(),
            )
            .exec(db)
            .await?;
    }
    Ok(())
}

/// Recompute a group's balances from scratch out of its ledger.
///
/// Deletes every balance row of the group, then replays all non-deleted
/// expenses (with their splits) and payments through [`apply`]. This is the
/// safety net if the incremental updates and the ledger ever disagree, and
/// it defines what "correct" means for `group_balances`. Run it inside a
/// transaction if other writers may be active.
///
/// # Errors
///
/// Database errors only.
pub async fn rebuild<C: ConnectionTrait>(db: &C, group_id: Uuid) -> Result<(), DbErr> {
    GroupBalances::delete_many()
        .filter(group_balances::Column::GroupId.eq(group_id))
        .exec(db)
        .await?;

    let mut deltas = Vec::new();
    let expenses = Expenses::find()
        .filter(expenses::Column::GroupId.eq(group_id))
        .filter(expenses::Column::DeletedAt.is_null())
        .find_with_related(ExpenseSplits)
        .all(db)
        .await?;
    for (expense, splits) in expenses {
        deltas.extend(expense_deltas(
            expense.paid_by_id,
            splits.iter().map(|s| (s.user_id, s.amount_minor)),
        ));
    }
    let payments = Payments::find()
        .filter(payments::Column::GroupId.eq(group_id))
        .filter(payments::Column::DeletedAt.is_null())
        .all(db)
        .await?;
    for p in payments {
        deltas.push(payment_delta(p.from_user_id, p.to_user_id, p.amount_minor));
    }
    apply(db, group_id, deltas).await
}

/// The group's non-zero balance rows. No authorization check; callers
/// verify membership first.
///
/// # Errors
///
/// Database errors only.
pub async fn for_group<C: ConnectionTrait>(
    db: &C,
    group_id: Uuid,
) -> Result<Vec<group_balances::Model>, DbErr> {
    GroupBalances::find()
        .filter(group_balances::Column::GroupId.eq(group_id))
        .filter(group_balances::Column::AmountMinor.ne(0))
        .all(db)
        .await
}

/// Collapse pairwise balances into one number per person: positive means
/// they are owed money overall, negative means they owe. People with no
/// balance rows are absent.
pub fn net_positions(rows: &[group_balances::Model]) -> BTreeMap<Uuid, i64> {
    let mut net = BTreeMap::new();
    for r in rows {
        *net.entry(r.user_a_id).or_default() -= r.amount_minor;
        *net.entry(r.user_b_id).or_default() += r.amount_minor;
    }
    net
}

/// A suggested payment that settles part of a group's debts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Transfer {
    pub from: Uuid,
    pub to: Uuid,
    pub amount_minor: i64,
}

/// Suggest the fewest payments that would settle the given net positions.
///
/// Greedy: repeatedly match the largest remaining debtor with the largest
/// remaining creditor and transfer the smaller of the two amounts. This
/// yields at most `debtors + creditors - 1` transfers. Ties are broken by
/// user id, so the suggestion is stable between calls. The result is a
/// suggestion only; nothing is stored.
pub fn suggest_settlements(net: &BTreeMap<Uuid, i64>) -> Vec<Transfer> {
    let mut debtors: Vec<(Uuid, i64)> = net
        .iter()
        .filter(|(_, v)| **v < 0)
        .map(|(u, v)| (*u, -*v))
        .collect();
    let mut creditors: Vec<(Uuid, i64)> = net
        .iter()
        .filter(|(_, v)| **v > 0)
        .map(|(u, v)| (*u, *v))
        .collect();
    debtors.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    creditors.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

    let mut transfers = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < debtors.len() && j < creditors.len() {
        let amount = std::cmp::min(debtors[i].1, creditors[j].1);
        transfers.push(Transfer {
            from: debtors[i].0,
            to: creditors[j].0,
            amount_minor: amount,
        });
        debtors[i].1 -= amount;
        creditors[j].1 -= amount;
        if debtors[i].1 == 0 {
            i += 1;
        }
        if creditors[j].1 == 0 {
            j += 1;
        }
    }
    transfers
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn ids(n: usize) -> Vec<Uuid> {
        let mut v: Vec<Uuid> = (0..n).map(|_| Uuid::new_v4()).collect();
        v.sort();
        v
    }

    fn row(a: Uuid, b: Uuid, amount: i64) -> group_balances::Model {
        group_balances::Model {
            group_id: Uuid::nil(),
            user_a_id: a,
            user_b_id: b,
            amount_minor: amount,
            updated_at: Utc::now().into(),
        }
    }

    #[test]
    fn pair_orders_ids_and_flips_sign() {
        let u = ids(2);
        assert_eq!(
            pair(u[0], u[1], 5),
            PairDelta {
                a: u[0],
                b: u[1],
                delta: 5
            }
        );
        assert_eq!(
            pair(u[1], u[0], 5),
            PairDelta {
                a: u[0],
                b: u[1],
                delta: -5
            }
        );
    }

    #[test]
    fn expense_and_payment_cancel_out() {
        let u = ids(2);
        // u[0] paid, so u[1] owes u[0] 400.
        let e = expense_deltas(u[0], [(u[0], 600), (u[1], 400)]);
        assert_eq!(
            e,
            vec![PairDelta {
                a: u[0],
                b: u[1],
                delta: -400
            }]
        );
        // u[1] pays u[0] 400 back.
        let p = payment_delta(u[1], u[0], 400);
        assert!(merge(e.into_iter().chain([p])).is_empty());
    }

    #[test]
    fn net_positions_and_suggested_settlements() {
        let u = ids(3);
        // u0 owes u1 300; u1 owes u2 300  ->  u0 -300, u1 0, u2 +300
        let rows = vec![row(u[0], u[1], 300), row(u[1], u[2], 300)];
        let net = net_positions(&rows);
        assert_eq!(net[&u[0]], -300);
        assert_eq!(net[&u[1]], 0);
        assert_eq!(net[&u[2]], 300);
        assert_eq!(
            suggest_settlements(&net),
            vec![Transfer {
                from: u[0],
                to: u[2],
                amount_minor: 300
            }]
        );
    }

    #[test]
    fn suggest_settlements_settles_everything() {
        let u = ids(4);
        let mut net = BTreeMap::new();
        net.insert(u[0], -700);
        net.insert(u[1], -300);
        net.insert(u[2], 400);
        net.insert(u[3], 600);
        let transfers = suggest_settlements(&net);
        let mut check = net.clone();
        for t in &transfers {
            *check.get_mut(&t.from).unwrap() += t.amount_minor;
            *check.get_mut(&t.to).unwrap() -= t.amount_minor;
        }
        assert!(check.values().all(|v| *v == 0), "{transfers:?}");
        assert!(transfers.len() <= 3);
    }
}
