//! Governed settings (ADR 0007): business settings that are versioned and changed only
//! through a proposal approved by a second person, never edited in place.
//!
//! A proposal moves `draft → submitted → approved | rejected`, or is withdrawn before a
//! decision. An approved proposal is the setting's version from the moment it was approved.
//! The first key is `pricing` (BD-04).

use std::str::FromStr;

use rust_decimal::{Decimal, RoundingStrategy};

use crate::catalogue::catalogue_enum;

/// A field that is wrong, named as the client sent it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct SettingsError {
    pub field: String,
    pub message: String,
}

pub(crate) fn invalid(field: impl Into<String>, message: impl Into<String>) -> SettingsError {
    SettingsError {
        field: field.into(),
        message: message.into(),
    }
}

catalogue_enum!(
    /// A setting that is governed. Each key has its own value shape and permissions.
    SettingKey, "key" {
        Pricing => "pricing",
        // Medina's accounts mapped to the accounting package's codes (plan `finance` A3).
        FinanceAccounts => "finance_accounts",
        // Tax codes with dated rates and the accounts they post to (A4; rates per BD-05).
        FinanceTax => "finance_tax",
        // Invoicing from deliveries: default tax code, product overrides, rounding, timing,
        // eTIMS (plan `finance` phase 7; BD-05 provisional defaults).
        FinanceInvoicing => "finance_invoicing",
        // The organization's details on branded documents: address, phone, email, website,
        // logo (plan `finance` phase 7.8; never on plain documents, BD-58).
        OrganizationDocuments => "organization_documents",
        // Credit control: the auto-hold rules, exempt customers, the daily run, the grace after
        // a person's release, write-off VAT and the suggested limit (plan `finance` phase 8).
        FinanceCreditControl => "finance_credit_control",
        // Each branch's own M-Pesa till and Gulf account under the shared paybill (plan
        // `finance-revision` section 5).
        BranchPaymentAccounts => "branch_payment_accounts",
    }
);

catalogue_enum!(
    /// Where a proposed change to a setting stands.
    ProposalStatus, "status" {
        Draft => "draft",
        Submitted => "submitted",
        Approved => "approved",
        Rejected => "rejected",
        Withdrawn => "withdrawn",
    }
);

catalogue_enum!(
    /// A step on a proposal.
    ProposalAction, "step" {
        Submit => "submit",
        Approve => "approve",
        Reject => "reject",
        Withdraw => "withdraw",
    }
);

impl ProposalStatus {
    /// Draft or submitted: not decided yet. One per organization and key at a time.
    pub fn is_pending(self) -> bool {
        matches!(self, Self::Draft | Self::Submitted)
    }
}

impl ProposalAction {
    /// Taken by the approver rather than the proposer.
    pub fn is_decision(self) -> bool {
        matches!(self, Self::Approve | Self::Reject)
    }

    /// The status a proposal in `from` moves to, or `None` when the step does not apply.
    pub fn next(self, from: ProposalStatus) -> Option<ProposalStatus> {
        use ProposalStatus as S;
        match (self, from) {
            (Self::Submit, S::Draft) => Some(S::Submitted),
            (Self::Approve, S::Submitted) => Some(S::Approved),
            (Self::Reject, S::Submitted) => Some(S::Rejected),
            (Self::Withdraw, S::Draft | S::Submitted) => Some(S::Withdrawn),
            _ => None,
        }
    }
}

/// Most characters in a comment.
pub const MAX_COMMENT_CHARS: usize = 1000;

/// A comment: trimmed, 1-1000 characters. Proposals and rejections need one.
pub fn comment(field: &str, raw: Option<&str>) -> Result<String, SettingsError> {
    let text = raw.map(str::trim).unwrap_or("");
    let chars = text.chars().count();
    if chars == 0 || chars > MAX_COMMENT_CHARS {
        return Err(invalid(
            field,
            format!("say why, in 1-{MAX_COMMENT_CHARS} characters"),
        ));
    }
    Ok(text.to_owned())
}

/// An optional comment: blank is none.
pub fn optional_comment(field: &str, raw: Option<&str>) -> Result<Option<String>, SettingsError> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some(_) => comment(field, raw).map(Some),
    }
}

catalogue_enum!(
    /// What a price is set from (BD-04): a markup on cost, or a margin on price.
    MarkupBasis, "markup_basis" {
        Markup => "markup",
        Margin => "margin",
    }
);

catalogue_enum!(
    /// How a computed price is rounded (BD-04; prices are VAT-exclusive).
    PriceRounding, "rounding" {
        HalfUpWholeShilling => "half_up_whole_shilling",
        HalfUpCent => "half_up_cent",
    }
);

impl PriceRounding {
    pub fn apply(self, price: Decimal) -> Decimal {
        let places = match self {
            Self::HalfUpWholeShilling => 0,
            Self::HalfUpCent => 2,
        };
        let mut rounded =
            price.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
        rounded.rescale(2);
        rounded
    }
}

/// The pricing setting (BD-04). Percentages are exact decimals, at most 2 places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PricingSettings {
    pub markup_basis: MarkupBasis,
    /// Least markup on cost for a main-store → branch price, percent.
    pub min_markup_main_to_branch: Decimal,
    /// Least markup on cost for a branch selling price, percent.
    pub min_markup_branch_selling: Decimal,
    /// A gross margin below this, percent, is flagged.
    pub margin_flag_below: Decimal,
    pub rounding: PriceRounding,
}

/// The pricing setting as typed: every field required.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PricingInput {
    pub markup_basis: String,
    pub min_markup_main_to_branch: String,
    pub min_markup_branch_selling: String,
    pub margin_flag_below: String,
    pub rounding: String,
}

/// Most a percentage may be: 1,000% markup.
const MAX_PERCENT: Decimal = Decimal::from_parts(1000, 0, 0, false, 0);
pub(crate) const HUNDRED: Decimal = Decimal::from_parts(100, 0, 0, false, 0);

/// A plain decimal such as `2`, `10` or `12.5`: no sign, no exponent, at most 2 places,
/// `0..=max` (below `max` when `below`).
pub(crate) fn percent(
    field: &str,
    raw: &str,
    max: Decimal,
    below: bool,
) -> Result<Decimal, SettingsError> {
    let text = raw.trim();
    let (int, frac) = text.split_once('.').unwrap_or((text, ""));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let plain = digits(int) && (frac.is_empty() && !text.ends_with('.') || digits(frac));
    let frac = frac.trim_end_matches('0');
    if !plain || int.len() > 6 {
        return Err(invalid(
            field,
            "must be a percentage as a plain decimal, such as \"10\" or \"12.5\"",
        ));
    }
    if frac.len() > 2 {
        return Err(invalid(field, "has at most 2 decimal places"));
    }
    let value = Decimal::from_str_exact(&format!(
        "{int}.{}",
        if frac.is_empty() { "0" } else { frac }
    ))
    .map_err(|_| invalid(field, "is not a number"))?
    .normalize();
    if value > max || (below && value == max) {
        return Err(invalid(
            field,
            format!(
                "must be from 0 to {}{max}",
                if below { "below " } else { "" }
            ),
        ));
    }
    Ok(value)
}

fn choice<T: FromStr>(field: &str, raw: &str, allowed: &str) -> Result<T, SettingsError> {
    raw.trim()
        .parse()
        .map_err(|_| invalid(field, format!("must be one of: {allowed}")))
}

impl PricingSettings {
    /// Every field checked; all errors at once, each named `{prefix}{field}`.
    pub fn parse(prefix: &str, input: &PricingInput) -> Result<Self, Vec<SettingsError>> {
        let at = |f: &str| format!("{prefix}{f}");
        let mut errors = Vec::new();
        let mut take = |r: Result<Decimal, SettingsError>| r.map_err(|e| errors.push(e)).ok();
        let main = take(percent(
            &at("min_markup_main_to_branch"),
            &input.min_markup_main_to_branch,
            MAX_PERCENT,
            false,
        ));
        let branch = take(percent(
            &at("min_markup_branch_selling"),
            &input.min_markup_branch_selling,
            MAX_PERCENT,
            false,
        ));
        let flag = take(percent(
            &at("margin_flag_below"),
            &input.margin_flag_below,
            HUNDRED,
            true,
        ));
        let basis =
            choice::<MarkupBasis>(&at("markup_basis"), &input.markup_basis, "markup, margin")
                .map_err(|e| errors.push(e))
                .ok();
        let rounding = choice::<PriceRounding>(
            &at("rounding"),
            &input.rounding,
            "half_up_whole_shilling, half_up_cent",
        )
        .map_err(|e| errors.push(e))
        .ok();
        // A margin is a share of the price: 100% or more can never be met (review 2026-12-06).
        if basis == Some(MarkupBasis::Margin) {
            for (field, value) in [
                ("min_markup_main_to_branch", main),
                ("min_markup_branch_selling", branch),
            ] {
                if value.is_some_and(|v| v >= HUNDRED) {
                    errors.push(invalid(
                        at(field),
                        "must be under 100 when prices are set as a margin",
                    ));
                }
            }
        }
        match (basis, main, branch, flag, rounding) {
            (Some(markup_basis), Some(main), Some(branch), Some(flag), Some(rounding))
                if errors.is_empty() =>
            {
                Ok(Self {
                    markup_basis,
                    min_markup_main_to_branch: main,
                    min_markup_branch_selling: branch,
                    margin_flag_below: flag,
                    rounding,
                })
            }
            _ => Err(errors),
        }
    }

    /// The canonical text of each field, as stored.
    pub fn to_input(&self) -> PricingInput {
        PricingInput {
            markup_basis: self.markup_basis.as_str().into(),
            min_markup_main_to_branch: self.min_markup_main_to_branch.normalize().to_string(),
            min_markup_branch_selling: self.min_markup_branch_selling.normalize().to_string(),
            margin_flag_below: self.margin_flag_below.normalize().to_string(),
            rounding: self.rounding.as_str().into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(main: &str, branch: &str, flag: &str) -> PricingInput {
        PricingInput {
            markup_basis: "markup".into(),
            min_markup_main_to_branch: main.into(),
            min_markup_branch_selling: branch.into(),
            margin_flag_below: flag.into(),
            rounding: "half_up_whole_shilling".into(),
        }
    }

    #[test]
    fn a_margin_minimum_must_be_under_one_hundred() {
        let mut i = input("2", "100", "15");
        assert!(PricingSettings::parse("", &i).is_ok(), "fine as a markup");
        i.markup_basis = "margin".into();
        let errors = PricingSettings::parse("", &i).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, "min_markup_branch_selling");
        i.min_markup_branch_selling = "99.99".into();
        assert!(PricingSettings::parse("", &i).is_ok());
    }

    #[test]
    fn pricing_values_are_exact_percentages() {
        let s = PricingSettings::parse("value.", &input(" 2 ", "10.0", "15.50")).unwrap();
        assert_eq!(s.min_markup_main_to_branch, Decimal::from(2));
        let canon = s.to_input();
        assert_eq!(
            (
                canon.min_markup_main_to_branch.as_str(),
                canon.min_markup_branch_selling.as_str(),
                canon.margin_flag_below.as_str()
            ),
            ("2", "10", "15.5")
        );
        assert!(PricingSettings::parse("", &input("0", "1000", "99.99")).is_ok());
        let fields = |i: &PricingInput| -> Vec<String> {
            PricingSettings::parse("value.", i)
                .unwrap_err()
                .into_iter()
                .map(|e| e.field)
                .collect()
        };
        assert_eq!(
            fields(&input("-2", "1e1", "100")),
            [
                "value.min_markup_main_to_branch",
                "value.min_markup_branch_selling",
                "value.margin_flag_below"
            ]
        );
        assert_eq!(
            fields(&input("2.005", "1000.01", "15.")),
            [
                "value.min_markup_main_to_branch",
                "value.min_markup_branch_selling",
                "value.margin_flag_below"
            ]
        );
        assert_eq!(
            fields(&PricingInput {
                markup_basis: "profit".into(),
                rounding: "up".into(),
                ..input("2", "10", "15")
            }),
            ["value.markup_basis", "value.rounding"]
        );
    }

    #[test]
    fn proposals_move_one_way() {
        use ProposalAction as A;
        use ProposalStatus as S;
        assert_eq!(A::Submit.next(S::Draft), Some(S::Submitted));
        assert_eq!(A::Approve.next(S::Submitted), Some(S::Approved));
        assert_eq!(A::Reject.next(S::Submitted), Some(S::Rejected));
        assert_eq!(A::Withdraw.next(S::Draft), Some(S::Withdrawn));
        assert_eq!(A::Withdraw.next(S::Submitted), Some(S::Withdrawn));
        assert_eq!(A::Approve.next(S::Draft), None);
        assert_eq!(A::Submit.next(S::Approved), None);
        assert_eq!(A::Withdraw.next(S::Approved), None);
        assert!(S::Draft.is_pending() && !S::Rejected.is_pending());
        assert!(A::Reject.is_decision() && !A::Withdraw.is_decision());
    }

    #[test]
    fn comments_are_required_and_bounded() {
        assert_eq!(comment("comment", Some("  why ")).unwrap(), "why");
        assert!(comment("comment", Some("  ")).is_err());
        assert!(comment("comment", None).is_err());
        assert!(comment("comment", Some(&"x".repeat(1001))).is_err());
        assert_eq!(optional_comment("comment", Some(" ")).unwrap(), None);
    }

    #[test]
    fn rounding_is_half_up() {
        let d = |t: &str| Decimal::from_str_exact(t).unwrap();
        let whole = PriceRounding::HalfUpWholeShilling;
        assert_eq!(whole.apply(d("110.50")).to_string(), "111.00");
        assert_eq!(whole.apply(d("110.49")).to_string(), "110.00");
        assert_eq!(
            PriceRounding::HalfUpCent.apply(d("111.115")).to_string(),
            "111.12"
        );
    }
}
