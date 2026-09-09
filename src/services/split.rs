//! Splitting an expense into per-person shares.
//!
//! Shares are integers in minor units and always sum to the expense amount.
//! Leftover cents are distributed by largest remainder, ties broken by user
//! id, so the same input always produces the same shares.

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::{
    entities::sea_orm_active_enums::SplitMethod,
    error::{AppError, AppResult},
};

/// One person's part of an expense.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub user_id: Uuid,
    pub amount_minor: i64,
    /// The percent or share count as entered, kept so the form can be
    /// reopened as the user left it. `None` for equal and exact splits.
    pub weight: Option<Decimal>,
}

/// How an expense is divided, as entered by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitSpec {
    /// Evenly among these people.
    Equal { users: Vec<Uuid> },
    /// Explicit amounts in minor units; must sum to the expense amount.
    Exact { amounts: Vec<(Uuid, i64)> },
    /// Percentages; must sum to exactly 100.
    Percent { percents: Vec<(Uuid, Decimal)> },
    /// Relative shares, e.g. 2 : 1 : 1.
    Shares { shares: Vec<(Uuid, Decimal)> },
}

/// Weights are stored as `numeric(12,4)`.
const WEIGHT_SCALE: u32 = 4;

impl SplitSpec {
    /// The database enum value for this split.
    pub fn method(&self) -> SplitMethod {
        match self {
            Self::Equal { .. } => SplitMethod::Equal,
            Self::Exact { .. } => SplitMethod::Exact,
            Self::Percent { .. } => SplitMethod::Percent,
            Self::Shares { .. } => SplitMethod::Shares,
        }
    }

    /// The people taking part in the split, in the order they were entered.
    /// May contain duplicates; `compute_shares` rejects those.
    pub fn user_ids(&self) -> Vec<Uuid> {
        match self {
            Self::Equal { users } => users.clone(),
            Self::Exact { amounts } => amounts.iter().map(|(u, _)| *u).collect(),
            Self::Percent { percents } => percents.iter().map(|(u, _)| *u).collect(),
            Self::Shares { shares } => shares.iter().map(|(u, _)| *u).collect(),
        }
    }
}

/// Divide `total_minor` among the people in `spec` and return one [`Share`]
/// per person.
///
/// The shares are integers in minor units and always sum to `total_minor`.
/// Any leftover cents from rounding are handed out one at a time by largest
/// remainder, ties broken by ascending user id, so the same input produces
/// the same output regardless of the order people were entered in. The
/// result is sorted by user id.
///
/// Weight-based methods (`Percent`, `Shares`) keep the entered weight on each
/// share, normalized (trailing zeros removed), so a form can be reopened as
/// the user left it.
///
/// # Errors
///
/// `Validation` when:
/// - `total_minor` is not positive
/// - nobody takes part, or someone appears twice
/// - an exact split has a negative share or does not sum to `total_minor`
/// - a percent split does not sum to exactly 100
/// - a weight is negative, has more than four decimal places, or every
///   weight is zero
pub fn compute_shares(total_minor: i64, spec: &SplitSpec) -> AppResult<Vec<Share>> {
    if total_minor <= 0 {
        return Err(AppError::Validation("amount must be positive".into()));
    }
    let users = spec.user_ids();
    if users.is_empty() {
        return Err(AppError::Validation(
            "an expense must be split among at least one person".into(),
        ));
    }
    let mut sorted = users.clone();
    sorted.sort();
    sorted.dedup();
    if sorted.len() != users.len() {
        return Err(AppError::Validation(
            "a person can only appear once in a split".into(),
        ));
    }

    let mut shares = match spec {
        SplitSpec::Equal { users } => {
            let weights: Vec<(Uuid, i128)> = users.iter().map(|u| (*u, 1)).collect();
            distribute(total_minor, &weights)?
                .into_iter()
                .map(|(user_id, amount_minor)| Share {
                    user_id,
                    amount_minor,
                    weight: None,
                })
                .collect()
        }
        SplitSpec::Exact { amounts } => {
            if amounts.iter().any(|(_, a)| *a < 0) {
                return Err(AppError::Validation("shares cannot be negative".into()));
            }
            let sum: i64 = amounts.iter().map(|(_, a)| *a).sum();
            if sum != total_minor {
                return Err(AppError::Validation(format!(
                    "shares add up to {sum} but the expense is {total_minor}"
                )));
            }
            amounts
                .iter()
                .map(|(user_id, amount_minor)| Share {
                    user_id: *user_id,
                    amount_minor: *amount_minor,
                    weight: None,
                })
                .collect()
        }
        SplitSpec::Percent { percents } => {
            let sum: Decimal = percents.iter().map(|(_, p)| *p).sum();
            if sum != Decimal::from(100) {
                return Err(AppError::Validation(format!(
                    "percentages add up to {sum} but must add up to 100"
                )));
            }
            weighted(total_minor, percents)?
        }
        SplitSpec::Shares { shares } => weighted(total_minor, shares)?,
    };

    shares.sort_by_key(|s| s.user_id);
    debug_assert_eq!(
        shares.iter().map(|s| s.amount_minor).sum::<i64>(),
        total_minor
    );
    Ok(shares)
}

/// Split by relative weights (`Percent` and `Shares`). Weights are scaled to
/// integers at four decimal places so the distribution is exact, and the
/// original weight is kept on each share.
///
/// # Errors
///
/// `Validation` for negative weights, weights with more than four decimal
/// places, or an all-zero weight set.
fn weighted(total_minor: i64, weights: &[(Uuid, Decimal)]) -> AppResult<Vec<Share>> {
    let mut scaled = Vec::with_capacity(weights.len());
    for (user, w) in weights {
        if w.is_sign_negative() {
            return Err(AppError::Validation("shares cannot be negative".into()));
        }
        if w.scale() > WEIGHT_SCALE {
            return Err(AppError::Validation(format!(
                "shares can have at most {WEIGHT_SCALE} decimal places"
            )));
        }
        let mut w = *w;
        w.rescale(WEIGHT_SCALE);
        scaled.push((*user, w.mantissa()));
    }
    let amounts = distribute(total_minor, &scaled)?;
    Ok(amounts
        .into_iter()
        .zip(weights)
        .map(|((user_id, amount_minor), (_, weight))| Share {
            user_id,
            amount_minor,
            weight: Some(weight.normalize()),
        })
        .collect())
}

/// Largest-remainder distribution of `total` over integer `weights`.
///
/// Each person first receives `floor(total * weight / weight_sum)`. The cents
/// left over (always fewer than the number of people) go one each to the
/// people with the largest fractional remainder, ties broken by smaller user
/// id. Amounts are returned in the input order.
///
/// # Errors
///
/// `Validation` if the weights sum to zero.
fn distribute(total: i64, weights: &[(Uuid, i128)]) -> AppResult<Vec<(Uuid, i64)>> {
    let weight_sum: i128 = weights.iter().map(|(_, w)| *w).sum();
    if weight_sum <= 0 {
        return Err(AppError::Validation(
            "at least one share must be greater than zero".into(),
        ));
    }
    let total = i128::from(total);
    let mut floors = Vec::with_capacity(weights.len());
    let mut remainders = Vec::with_capacity(weights.len());
    for (i, (user, w)) in weights.iter().enumerate() {
        let numerator = total * w;
        floors.push((*user, numerator / weight_sum));
        remainders.push((i, numerator % weight_sum, *user));
    }
    let mut leftover = total - floors.iter().map(|(_, f)| *f).sum::<i128>();
    // Largest remainder first; ties go to the smaller user id.
    remainders.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    for (i, _, _) in remainders {
        if leftover == 0 {
            break;
        }
        floors[i].1 += 1;
        leftover -= 1;
    }
    Ok(floors
        .into_iter()
        .map(|(u, a)| (u, i64::try_from(a).expect("share fits in i64")))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros_free::dec;

    // Tiny stand-in for the `rust_decimal_macros` crate so tests read well.
    mod rust_decimal_macros_free {
        macro_rules! dec {
            ($e:expr) => {
                stringify!($e).parse::<rust_decimal::Decimal>().unwrap()
            };
        }
        pub(crate) use dec;
    }

    fn users(n: usize) -> Vec<Uuid> {
        let mut v: Vec<Uuid> = (0..n).map(|_| Uuid::new_v4()).collect();
        v.sort();
        v
    }

    fn amounts(shares: &[Share]) -> Vec<i64> {
        shares.iter().map(|s| s.amount_minor).collect()
    }

    #[test]
    fn equal_split_distributes_leftover_cents_deterministically() {
        let u = users(3);
        let shares = compute_shares(1000, &SplitSpec::Equal { users: u.clone() }).unwrap();
        // 333.33.. each; the two smallest ids get the extra cents (all remainders tie).
        assert_eq!(amounts(&shares), vec![334, 333, 333]);
        assert_eq!(shares.iter().map(|s| s.user_id).collect::<Vec<_>>(), u);
        assert!(shares.iter().all(|s| s.weight.is_none()));
    }

    #[test]
    fn equal_split_is_independent_of_input_order() {
        let u = users(3);
        let mut reversed = u.clone();
        reversed.reverse();
        let a = compute_shares(1001, &SplitSpec::Equal { users: u }).unwrap();
        let b = compute_shares(1001, &SplitSpec::Equal { users: reversed }).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn exact_split_must_sum_to_total() {
        let u = users(2);
        let ok = SplitSpec::Exact {
            amounts: vec![(u[0], 700), (u[1], 300)],
        };
        assert_eq!(amounts(&compute_shares(1000, &ok).unwrap()), vec![700, 300]);
        let bad = SplitSpec::Exact {
            amounts: vec![(u[0], 700), (u[1], 200)],
        };
        assert!(matches!(
            compute_shares(1000, &bad),
            Err(AppError::Validation(_))
        ));
    }

    #[test]
    fn percent_split_rounds_by_largest_remainder() {
        let u = users(3);
        let spec = SplitSpec::Percent {
            percents: vec![(u[0], dec!(33.3)), (u[1], dec!(33.3)), (u[2], dec!(33.4))],
        };
        let shares = compute_shares(1000, &spec).unwrap();
        // 333.0, 333.0, 334.0 exactly.
        assert_eq!(amounts(&shares), vec![333, 333, 334]);
        assert_eq!(shares[2].weight, Some(dec!(33.4)));

        let spec = SplitSpec::Percent {
            percents: vec![(u[0], dec!(50)), (u[1], dec!(25)), (u[2], dec!(25))],
        };
        // 1001 * 0.5 = 500.5, 250.25, 250.25 -> 500 + 250 + 250 = 1000, leftover 1
        // goes to the largest remainder (u[0] with .5).
        assert_eq!(
            amounts(&compute_shares(1001, &spec).unwrap()),
            vec![501, 250, 250]
        );
    }

    #[test]
    fn percent_split_must_sum_to_100() {
        let u = users(2);
        let spec = SplitSpec::Percent {
            percents: vec![(u[0], dec!(60)), (u[1], dec!(30))],
        };
        assert!(matches!(
            compute_shares(1000, &spec),
            Err(AppError::Validation(_))
        ));
    }

    #[test]
    fn shares_split_uses_ratios() {
        let u = users(3);
        let spec = SplitSpec::Shares {
            shares: vec![(u[0], dec!(2)), (u[1], dec!(1)), (u[2], dec!(1))],
        };
        assert_eq!(
            amounts(&compute_shares(1000, &spec).unwrap()),
            vec![500, 250, 250]
        );
        // 999 / 4 = 249.75 per share: floors 499, 249, 249 = 997, leftover 2.
        // Remainders: 1998%4=2, 999%4=3, 999%4=3 -> u[1] and u[2] get the cents.
        assert_eq!(
            amounts(&compute_shares(999, &spec).unwrap()),
            vec![499, 250, 250]
        );
    }

    #[test]
    fn rejects_bad_input() {
        let u = users(2);
        assert!(compute_shares(0, &SplitSpec::Equal { users: u.clone() }).is_err());
        assert!(compute_shares(100, &SplitSpec::Equal { users: vec![] }).is_err());
        assert!(
            compute_shares(
                100,
                &SplitSpec::Equal {
                    users: vec![u[0], u[0]]
                }
            )
            .is_err()
        );
        let zero = SplitSpec::Shares {
            shares: vec![(u[0], dec!(0)), (u[1], dec!(0))],
        };
        assert!(compute_shares(100, &zero).is_err());
        let negative = SplitSpec::Shares {
            shares: vec![(u[0], dec!(-1)), (u[1], dec!(2))],
        };
        assert!(compute_shares(100, &negative).is_err());
    }
}
