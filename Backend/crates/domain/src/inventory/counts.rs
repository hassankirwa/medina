//! Stock counts (stock take; plan `stock-take`, ADR 0018). Pure rules only.
//!
//! A count is started at one site over a scope (the whole site, or chosen locations and/or
//! SKUs), counted blind by people holding `inventory.count.post`, submitted once every sheet
//! line has a count, and reviewed by a holder of `inventory.count.approve` who neither counted
//! nor submitted it: lines are sent back for a recount, or the count is approved (the variances
//! post to the ledger as `count` postings of at most [`MAX_LINES`](super::MAX_LINES) lines, with
//! a finance entry at average cost) or cancelled. The expected quantity of a line is the
//! balance when its count is saved, so stock moving elsewhere in the site does not distort it.

use rust_decimal::Decimal;

use crate::catalogue::catalogue_enum;
use crate::costing::round_money;

catalogue_enum!(
    /// Where a count is in its life.
    CountStatus, "status" {
        Counting => "counting",
        Submitted => "submitted",
        Posted => "posted",
        Cancelled => "cancelled",
    }
);

catalogue_enum!(
    /// A step that changes a count's status.
    CountStep, "step" {
        Submit => "submit",
        Recount => "recount",
        Approve => "approve",
        Cancel => "cancel",
    }
);

/// Most lines one count's sheet may hold (a whole main warehouse fits).
pub const MAX_SHEET_LINES: usize = 20_000;
/// Most locations, SKUs, products or categories a scope may name.
pub const MAX_SCOPE_ITEMS: usize = 2_000;
/// Most units entered on one line; far above any real shelf.
pub const MAX_ENTERED: i64 = 1_000_000_000;

/// Why count input was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct CountError {
    pub field: &'static str,
    pub message: String,
}

fn invalid(field: &'static str, message: impl Into<String>) -> CountError {
    CountError {
        field,
        message: message.into(),
    }
}

impl CountStatus {
    /// The status `step` leads to, or `None` when it cannot be taken from here.
    pub fn after(self, step: CountStep) -> Option<Self> {
        use CountStatus as S;
        match (self, step) {
            (S::Counting, CountStep::Submit) => Some(S::Submitted),
            (S::Submitted, CountStep::Recount) => Some(S::Counting),
            (S::Submitted, CountStep::Approve) => Some(S::Posted),
            (S::Counting | S::Submitted, CountStep::Cancel) => Some(S::Cancelled),
            _ => None,
        }
    }

    /// Lines are counted (saved, added) only while counting.
    pub fn countable(self) -> bool {
        self == Self::Counting
    }

    /// Open: its scope is held (one open count per location and SKU) and, when chosen, frozen.
    pub fn open(self) -> bool {
        matches!(self, Self::Counting | Self::Submitted)
    }
}

impl CountStep {
    /// Taken by a reviewer (four eyes): never by whoever counted or submitted.
    pub fn is_review(self) -> bool {
        matches!(self, Self::Recount | Self::Approve)
    }
}

/// A quantity entered on a line: zero ("none found") or more, in the entered unit.
pub fn entered(value: i64) -> Result<i64, CountError> {
    if value < 0 {
        return Err(invalid("quantity", "must be zero (none found) or more"));
    }
    if value > MAX_ENTERED {
        return Err(invalid(
            "quantity",
            format!("must be at most {MAX_ENTERED}"),
        ));
    }
    Ok(value)
}

/// What the count found against the balance when the line was saved: counted − expected.
/// Positive is a gain, negative a loss.
pub fn variance(counted: i64, expected: i64) -> i64 {
    counted - expected
}

/// A reason: required on every line with a variance, 1-500 characters, never blank.
pub fn line_reason(variance: i64, reason: Option<&str>) -> Result<Option<String>, CountError> {
    match reason.map(str::trim) {
        Some(r) if r.chars().count() > 500 => {
            Err(invalid("reason", "must be at most 500 characters"))
        }
        Some(r) if !r.is_empty() => Ok(Some(r.to_owned())),
        _ if variance != 0 => Err(invalid("reason", "say why the count differs")),
        _ => Ok(None),
    }
}

/// A free-text reason for a step (cancel, lift the freeze): 1-500 characters.
pub fn step_reason(reason: &str) -> Result<String, CountError> {
    let r = reason.trim();
    if r.is_empty() || r.chars().count() > 500 {
        return Err(invalid("reason", "1-500 characters: say why"));
    }
    Ok(r.to_owned())
}

/// The value of a variance at `unit_cost` per base unit, to the cent.
pub fn value(variance: i64, unit_cost: Decimal) -> Option<Decimal> {
    unit_cost
        .checked_mul(Decimal::from(variance))
        .map(round_money)
}

/// A count's variances at cost: what it lost and what it gained (both positive), for the
/// finance entry: losses Dr stock count differences / Cr inventory, gains the reverse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CountValue {
    pub losses: Decimal,
    pub gains: Decimal,
}

impl CountValue {
    /// Adds one line's value (signed: negative is a loss).
    pub fn add(&mut self, line_value: Decimal) {
        if line_value < Decimal::ZERO {
            self.losses -= line_value;
        } else {
            self.gains += line_value;
        }
    }

    /// Gains less losses.
    pub fn net(self) -> Decimal {
        self.gains - self.losses
    }

    /// Nothing to post: no value lost or gained.
    pub fn is_zero(self) -> bool {
        self.losses.is_zero() && self.gains.is_zero()
    }
}

/// Splits `n` variance lines into consecutive postings of at most `max` lines each:
/// `(start, end)` index ranges.
pub fn chunks(n: usize, max: usize) -> Vec<(usize, usize)> {
    let max = max.max(1);
    (0..n)
        .step_by(max)
        .map(|start| (start, (start + max).min(n)))
        .collect()
}

/// The count's reference: `SC-<branch code>-000001`, numbered per site (ADR 0006).
pub fn reference(branch_code: &str, number: i32) -> String {
    format!("SC-{}-{number:06}", branch_code.to_ascii_uppercase())
}

/// The scope as asked: every list at most [`MAX_SCOPE_ITEMS`]; all empty is the whole site.
pub fn check_scope(lists: &[(&'static str, usize)]) -> Result<(), CountError> {
    for (field, len) in lists {
        if *len > MAX_SCOPE_ITEMS {
            return Err(invalid(
                field,
                format!("at most {MAX_SCOPE_ITEMS} in one count"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_moves_through_its_steps() {
        use CountStatus as S;
        use CountStep as T;
        assert_eq!(S::Counting.after(T::Submit), Some(S::Submitted));
        assert_eq!(S::Submitted.after(T::Recount), Some(S::Counting));
        assert_eq!(S::Submitted.after(T::Approve), Some(S::Posted));
        assert_eq!(S::Counting.after(T::Cancel), Some(S::Cancelled));
        assert_eq!(S::Submitted.after(T::Cancel), Some(S::Cancelled));
        assert_eq!(S::Counting.after(T::Approve), None, "submit first");
        assert_eq!(S::Counting.after(T::Recount), None);
        assert_eq!(S::Submitted.after(T::Submit), None);
        for done in [S::Posted, S::Cancelled] {
            for step in CountStep::ALL {
                assert_eq!(done.after(*step), None, "{done} {step}");
            }
            assert!(!done.open() && !done.countable());
        }
        assert!(S::Counting.countable() && !S::Submitted.countable());
        assert!(S::Counting.open() && S::Submitted.open());
        assert!(T::Approve.is_review() && T::Recount.is_review());
        assert!(!T::Submit.is_review() && !T::Cancel.is_review());
    }

    #[test]
    fn the_variance_is_against_the_balance_when_the_line_was_saved() {
        // 40 on the shelf when counted, 37 found: 3 lost, whatever moved later.
        assert_eq!(variance(37, 40), -3);
        assert_eq!(variance(5, 0), 5, "found stock");
        assert_eq!(variance(0, 0), 0);
        assert_eq!(entered(0), Ok(0), "none found");
        assert!(entered(-1).is_err());
        assert!(entered(MAX_ENTERED + 1).is_err());
    }

    #[test]
    fn every_variance_needs_a_reason() {
        assert_eq!(line_reason(0, None), Ok(None));
        assert_eq!(line_reason(0, Some("  ")), Ok(None));
        assert_eq!(
            line_reason(-3, Some(" broken bottles ")),
            Ok(Some("broken bottles".into()))
        );
        assert_eq!(line_reason(-3, None).map_err(|e| e.field), Err("reason"));
        assert_eq!(
            line_reason(2, Some(" ")).map_err(|e| e.field),
            Err("reason")
        );
        assert!(line_reason(2, Some(&"x".repeat(501))).is_err());
        assert!(step_reason(" ").is_err());
        assert_eq!(
            step_reason(" recount tomorrow "),
            Ok("recount tomorrow".into())
        );
    }

    #[test]
    fn variances_are_valued_and_split_into_losses_and_gains() {
        let cost = Decimal::new(2_485, 3); // 2.485 a tablet
        assert_eq!(value(-3, cost), Some(Decimal::new(-746, 2)));
        assert_eq!(value(4, cost), Some(Decimal::new(994, 2)));
        let mut total = CountValue::default();
        assert!(total.is_zero());
        for v in [Decimal::new(-746, 2), Decimal::new(994, 2), Decimal::ZERO] {
            total.add(v);
        }
        assert_eq!(total.losses, Decimal::new(746, 2));
        assert_eq!(total.gains, Decimal::new(994, 2));
        assert_eq!(total.net(), Decimal::new(248, 2));
        assert!(!total.is_zero());
    }

    #[test]
    fn variances_post_in_chunks_of_at_most_the_ledger_limit() {
        assert_eq!(chunks(0, 500), Vec::<(usize, usize)>::new());
        assert_eq!(chunks(500, 500), vec![(0, 500)]);
        assert_eq!(chunks(501, 500), vec![(0, 500), (500, 501)]);
        assert_eq!(chunks(1200, 500), vec![(0, 500), (500, 1000), (1000, 1200)]);
    }

    #[test]
    fn a_count_is_numbered_per_site() {
        assert_eq!(reference("main", 1), "SC-MAIN-000001");
        assert_eq!(reference("BR-A", 42), "SC-BR-A-000042");
        assert!(check_scope(&[("location_ids", 3), ("sku_ids", 0)]).is_ok());
        assert_eq!(
            check_scope(&[("sku_ids", MAX_SCOPE_ITEMS + 1)]).map_err(|e| e.field),
            Err("sku_ids")
        );
    }

    #[test]
    fn stored_text_round_trips() {
        for s in CountStatus::ALL {
            assert_eq!(s.as_str().parse::<CountStatus>(), Ok(*s));
        }
        for s in CountStep::ALL {
            assert_eq!(s.as_str().parse::<CountStep>(), Ok(*s));
        }
    }
}
