//! Credit control (plan `finance` phase 8, rules 2-5; gate Q1, Q2, Q4): the governed setting
//! `finance_credit_control`, the pure evaluation of a customer's facts against its rules, and
//! the suggested credit limit.
//!
//! - Each rule is off, warns (a notice, no status change) or holds (through the Customers
//!   command, rule 1). Every threshold is in the setting; nothing is hard-coded. Until the
//!   director approves a value the rules do not run; `CreditControl::sample` prefills the first
//!   proposal with the product owner's sample defaults (Q4).
//! - The rules hold only an active customer and release only their own hold, when nothing holds
//!   any more and `release_when_clear` is on. A block or a person's hold is never touched.
//! - Q1: after a person releases an auto-hold, for `release_grace_days` only a new fact (an
//!   invoice, cheque or promise not behind the released hold) holds again.
//! - Suggested limit: average monthly sales over `months` (or the history there is) times the
//!   payment terms in months, times `cover`, rounded up to `round_to`; one step lower when the
//!   customer pays on average more than `slow_days` past the terms. None for cash customers;
//!   "not enough history" under `min_months`.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use time::{Date, Duration};
use uuid::Uuid;

use super::money::Money;
use crate::catalogue::catalogue_enum;
use crate::sales::customers::{CustomerStatus, StatusSource};
use crate::settings::{SettingsError, invalid};
use crate::shared::amount::Decimal;
use crate::shared::ids::CustomerId;

/// Most exempt customers one value lists.
pub const MAX_EXEMPT: usize = 500;
/// The longest reason the rules write (a customer's status reason).
pub const MAX_REASON_CHARS: usize = 500;

catalogue_enum!(
    /// What a rule does when it finds something.
    RuleMode, "mode" {
        Off => "off",
        Warn => "warn",
        Hold => "hold",
    }
);

catalogue_enum!(
    /// One of the credit rules.
    Rule, "rule" {
        Overdue => "overdue",
        OverLimit => "over_limit",
        BouncedCheque => "bounced_cheque",
        BrokenPromise => "broken_promise",
    }
);

catalogue_enum!(
    /// How a write-off treats VAT (Q2): the gross always goes to bad debts; with
    /// `claim_relief` finance may then claim the VAT back (finance gaps G4).
    WriteOffVat, "write_off_vat" {
        Gross => "gross",
        ClaimRelief => "claim_relief",
    }
);

// ---------------------------------------------------------------------------
// The setting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverdueRuleInput {
    pub mode: RuleMode,
    /// An invoice more than this many days past its due date.
    pub days: i64,
    /// Ignore an invoice with less than this still due ("1000.00").
    pub ignore_under: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverLimitRuleInput {
    pub mode: RuleMode,
    /// Credit used above this percent of the limit.
    pub percent: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BouncedChequeRuleInput {
    pub mode: RuleMode,
    /// A cheque bounced within this many days.
    pub days: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokenPromiseRuleInput {
    pub mode: RuleMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExemptInput {
    pub customer_id: Uuid,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestedLimitInput {
    /// Months of sales looked at.
    pub months: i64,
    /// Times the expected exposure ("1.2").
    pub cover: String,
    /// Rounded up to a multiple of this ("10000").
    pub round_to: String,
    /// One step lower when the average days to pay pass the terms by more than this.
    pub slow_days: i64,
    /// Fewer months of history than this: no suggestion.
    pub min_months: i64,
}

/// What a proposal carries (and what is stored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreditControlInput {
    pub overdue: OverdueRuleInput,
    pub over_limit: OverLimitRuleInput,
    pub bounced_cheque: BouncedChequeRuleInput,
    pub broken_promise: BrokenPromiseRuleInput,
    #[serde(default)]
    pub exempt: Vec<ExemptInput>,
    pub release_when_clear: bool,
    /// The daily run, Nairobi time ("06:00").
    pub run_at: String,
    pub release_grace_days: i64,
    pub write_off_vat: WriteOffVat,
    /// Invoices older than this many years qualify for VAT relief (1-10; finance gaps G4).
    #[serde(default = "default_relief_years")]
    pub relief_years: i64,
    pub suggested_limit: SuggestedLimitInput,
    /// Using a balance received at another branch must be confirmed by someone other than who
    /// asked (finance revision 4.4). Off: a Balance approver may confirm their own request.
    #[serde(default)]
    pub balance_approver_must_differ: bool,
    /// Cash refunds up to this ("2000.00"), for one customer in a day, need only the head of
    /// branch's approval (finance revision section 8). Blank: every refund goes to the
    /// director.
    #[serde(default)]
    pub cash_refund_limit: Option<String>,
}

fn default_relief_years() -> i64 {
    super::vat_relief::DEFAULT_RELIEF_YEARS
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exempt {
    pub customer_id: CustomerId,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedLimitRule {
    pub months: i64,
    pub cover: Decimal,
    pub round_to: Money,
    pub slow_days: i64,
    pub min_months: i64,
}

/// A checked credit control value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditControl {
    pub overdue: RuleMode,
    pub overdue_days: i64,
    pub overdue_ignore_under: Money,
    pub over_limit: RuleMode,
    pub over_limit_percent: i64,
    pub bounced_cheque: RuleMode,
    pub bounced_cheque_days: i64,
    pub broken_promise: RuleMode,
    pub exempt: Vec<Exempt>,
    pub release_when_clear: bool,
    /// Hour and minute, Nairobi.
    pub run_at: (u8, u8),
    pub release_grace_days: i64,
    pub write_off_vat: WriteOffVat,
    pub relief_years: i64,
    pub suggested_limit: SuggestedLimitRule,
    pub balance_approver_must_differ: bool,
    pub cash_refund_limit: Option<Money>,
}

fn whole(
    errors: &mut Vec<SettingsError>,
    field: String,
    value: i64,
    range: std::ops::RangeInclusive<i64>,
) -> i64 {
    if !range.contains(&value) {
        errors.push(invalid(
            field,
            format!("must be {} to {}", range.start(), range.end()),
        ));
    }
    value
}

fn money(errors: &mut Vec<SettingsError>, field: String, raw: &str, positive: bool) -> Money {
    match Money::parse("amount", raw) {
        Ok(m) if positive && m.is_zero() => {
            errors.push(invalid(field, "must be more than zero"));
            m
        }
        Ok(m) => m,
        Err(_) => {
            errors.push(invalid(
                field,
                "must be an amount such as \"1000\" or \"1000.00\"",
            ));
            Money::ZERO
        }
    }
}

fn clock(raw: &str) -> Option<(u8, u8)> {
    let (h, m) = raw.trim().split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u8, u8) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

impl CreditControl {
    /// The product owner's sample defaults (gate Q4, Q1, Q2): they prefill the first proposal
    /// and are in force only once the director approves them.
    pub fn sample() -> CreditControlInput {
        CreditControlInput {
            overdue: OverdueRuleInput {
                mode: RuleMode::Hold,
                days: 60,
                ignore_under: "1000.00".into(),
            },
            over_limit: OverLimitRuleInput {
                mode: RuleMode::Hold,
                percent: 110,
            },
            bounced_cheque: BouncedChequeRuleInput {
                mode: RuleMode::Hold,
                days: 90,
            },
            broken_promise: BrokenPromiseRuleInput {
                mode: RuleMode::Warn,
            },
            exempt: Vec::new(),
            release_when_clear: true,
            run_at: "06:00".into(),
            release_grace_days: 7,
            write_off_vat: WriteOffVat::Gross,
            relief_years: default_relief_years(),
            balance_approver_must_differ: false,
            cash_refund_limit: None,
            suggested_limit: SuggestedLimitInput {
                months: 12,
                cover: "1.2".into(),
                round_to: "10000.00".into(),
                slow_days: 15,
                min_months: 3,
            },
        }
    }

    /// Checks every field; errors are keyed `{prefix}field`.
    pub fn parse(prefix: &str, input: &CreditControlInput) -> Result<Self, Vec<SettingsError>> {
        let mut errors = Vec::new();
        let at = |f: &str| format!("{prefix}{f}");
        let overdue_days = whole(&mut errors, at("overdue.days"), input.overdue.days, 1..=365);
        let overdue_ignore_under = money(
            &mut errors,
            at("overdue.ignore_under"),
            &input.overdue.ignore_under,
            false,
        );
        let over_limit_percent = whole(
            &mut errors,
            at("over_limit.percent"),
            input.over_limit.percent,
            50..=500,
        );
        let bounced_cheque_days = whole(
            &mut errors,
            at("bounced_cheque.days"),
            input.bounced_cheque.days,
            1..=365,
        );
        if input.exempt.len() > MAX_EXEMPT {
            errors.push(invalid(
                at("exempt"),
                format!("at most {MAX_EXEMPT} customers"),
            ));
        }
        let mut seen = BTreeSet::new();
        let mut exempt = Vec::with_capacity(input.exempt.len());
        for (i, e) in input.exempt.iter().enumerate() {
            let reason = e.reason.trim();
            if reason.is_empty() || reason.chars().count() > MAX_REASON_CHARS {
                errors.push(invalid(
                    at(&format!("exempt[{i}].reason")),
                    format!("say why, in 1-{MAX_REASON_CHARS} characters"),
                ));
            }
            if !seen.insert(e.customer_id) {
                errors.push(invalid(
                    at(&format!("exempt[{i}].customer_id")),
                    "is listed twice",
                ));
            }
            exempt.push(Exempt {
                customer_id: CustomerId::from_uuid(e.customer_id),
                reason: reason.to_owned(),
            });
        }
        let run_at = clock(&input.run_at).unwrap_or_else(|| {
            errors.push(invalid(at("run_at"), "must be a time such as \"06:00\""));
            (6, 0)
        });
        let release_grace_days = whole(
            &mut errors,
            at("release_grace_days"),
            input.release_grace_days,
            0..=90,
        );
        let relief_years = whole(&mut errors, at("relief_years"), input.relief_years, 1..=10);
        let s = &input.suggested_limit;
        let months = whole(&mut errors, at("suggested_limit.months"), s.months, 1..=36);
        let cover = match Decimal::from_str_exact(s.cover.trim()) {
            Ok(c) if c >= Decimal::ONE && c <= Decimal::from(3) && c.normalize().scale() <= 2 => c,
            _ => {
                errors.push(invalid(
                    at("suggested_limit.cover"),
                    "must be 1 to 3, at most 2 decimals (\"1.2\")",
                ));
                Decimal::ONE
            }
        };
        let round_to = money(
            &mut errors,
            at("suggested_limit.round_to"),
            &s.round_to,
            true,
        );
        let slow_days = whole(
            &mut errors,
            at("suggested_limit.slow_days"),
            s.slow_days,
            0..=180,
        );
        let min_months = whole(
            &mut errors,
            at("suggested_limit.min_months"),
            s.min_months,
            1..=36,
        );
        if min_months > months {
            errors.push(invalid(
                at("suggested_limit.min_months"),
                "cannot be more than the months looked at",
            ));
        }
        let cash_refund_limit = input
            .cash_refund_limit
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| money(&mut errors, at("cash_refund_limit"), l, true));
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(Self {
            overdue: input.overdue.mode,
            overdue_days,
            overdue_ignore_under,
            over_limit: input.over_limit.mode,
            over_limit_percent,
            bounced_cheque: input.bounced_cheque.mode,
            bounced_cheque_days,
            broken_promise: input.broken_promise.mode,
            exempt,
            release_when_clear: input.release_when_clear,
            run_at,
            release_grace_days,
            write_off_vat: input.write_off_vat,
            relief_years,
            balance_approver_must_differ: input.balance_approver_must_differ,
            cash_refund_limit,
            suggested_limit: SuggestedLimitRule {
                months,
                cover: cover.normalize(),
                round_to,
                slow_days,
                min_months,
            },
        })
    }

    /// The canonical input: what is stored and read back.
    pub fn to_input(&self) -> CreditControlInput {
        CreditControlInput {
            overdue: OverdueRuleInput {
                mode: self.overdue,
                days: self.overdue_days,
                ignore_under: self.overdue_ignore_under.to_string(),
            },
            over_limit: OverLimitRuleInput {
                mode: self.over_limit,
                percent: self.over_limit_percent,
            },
            bounced_cheque: BouncedChequeRuleInput {
                mode: self.bounced_cheque,
                days: self.bounced_cheque_days,
            },
            broken_promise: BrokenPromiseRuleInput {
                mode: self.broken_promise,
            },
            exempt: self
                .exempt
                .iter()
                .map(|e| ExemptInput {
                    customer_id: e.customer_id.as_uuid(),
                    reason: e.reason.clone(),
                })
                .collect(),
            release_when_clear: self.release_when_clear,
            run_at: format!("{:02}:{:02}", self.run_at.0, self.run_at.1),
            release_grace_days: self.release_grace_days,
            write_off_vat: self.write_off_vat,
            relief_years: self.relief_years,
            balance_approver_must_differ: self.balance_approver_must_differ,
            cash_refund_limit: self.cash_refund_limit.map(|l| l.to_string()),
            suggested_limit: SuggestedLimitInput {
                months: self.suggested_limit.months,
                cover: self.suggested_limit.cover.to_string(),
                round_to: self.suggested_limit.round_to.to_string(),
                slow_days: self.suggested_limit.slow_days,
                min_months: self.suggested_limit.min_months,
            },
        }
    }

    fn mode(&self, rule: Rule) -> RuleMode {
        match rule {
            Rule::Overdue => self.overdue,
            Rule::OverLimit => self.over_limit,
            Rule::BouncedCheque => self.bounced_cheque,
            Rule::BrokenPromise => self.broken_promise,
        }
    }

    pub fn exemption(&self, customer: CustomerId) -> Option<&Exempt> {
        self.exempt.iter().find(|e| e.customer_id == customer)
    }
}

// ---------------------------------------------------------------------------
// Evaluation
// ---------------------------------------------------------------------------

/// An invoice (or opening invoice) still open on the customer's account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenInvoice {
    /// The receivable line.
    pub id: Uuid,
    /// INV-2026-00141, an opening invoice's number, or the entry's code.
    pub document: String,
    pub due_date: Date,
    pub balance_due: Money,
}

/// A cheque payment of the customer that was reversed (bounced).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BouncedCheque {
    pub id: Uuid,
    /// RCP-2026-00012.
    pub document: String,
    pub bounced_on: Date,
    pub amount: Money,
}

/// A promise to pay that was broken (collections, phase 8.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenPromise {
    pub id: Uuid,
    pub due_date: Date,
    pub amount: Money,
}

/// What finance knows about one customer on the day of the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub customer: CustomerId,
    pub open_invoices: Vec<OpenInvoice>,
    /// `None`: no limit set; zero: no credit.
    pub credit_limit: Option<Money>,
    /// Open invoices less unmatched credits plus open orders; may be below zero.
    pub credit_used: Decimal,
    pub bounced_cheques: Vec<BouncedCheque>,
    pub broken_promises: Vec<BrokenPromise>,
}

/// One thing a rule found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub rule: Rule,
    pub mode: RuleMode,
    /// What it is about, stable across runs: `overdue:<line>`, `over_limit`, `bounced:<id>`,
    /// `promise:<id>`.
    pub key: String,
    /// "INV-2026-00141 66 days overdue (rule > 60)".
    pub text: String,
}

/// Q1: a person released an auto-hold on `released_on`; until `until`, only facts not in
/// `known` (those behind the released hold) hold again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grace {
    pub released_on: Date,
    pub until: Date,
    pub known: BTreeSet<String>,
}

impl Grace {
    pub fn new(released_on: Date, days: i64, known: BTreeSet<String>) -> Self {
        Self {
            released_on,
            until: released_on + Duration::days(days),
            known,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Evaluation {
    /// The customer is exempt: nothing applies.
    pub exempt: bool,
    pub holds: Vec<Finding>,
    pub warnings: Vec<Finding>,
    /// Would hold, but the grace after a person's release covers them.
    pub waived: Vec<Finding>,
}

fn kes(amount: Decimal) -> String {
    let mut a = amount.round_dp(2);
    a.rescale(2);
    let text = a.abs().to_string();
    let (whole, cents) = text.split_once('.').unwrap_or((&text, "00"));
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if a.is_sign_negative() && !a.is_zero() {
        "-"
    } else {
        ""
    };
    format!("KES {sign}{grouped}.{cents}")
}

/// Applies the rules to one customer's facts on `today`.
pub fn evaluate(
    facts: &Facts,
    settings: &CreditControl,
    today: Date,
    grace: Option<&Grace>,
) -> Evaluation {
    if settings.exemption(facts.customer).is_some() {
        return Evaluation {
            exempt: true,
            ..Evaluation::default()
        };
    }
    let mut found = Vec::new();
    let mut push = |rule: Rule, key: String, text: String| {
        let mode = settings.mode(rule);
        if mode != RuleMode::Off {
            found.push(Finding {
                rule,
                mode,
                key,
                text,
            });
        }
    };
    for inv in &facts.open_invoices {
        let days = (today - inv.due_date).whole_days();
        if days > settings.overdue_days && inv.balance_due >= settings.overdue_ignore_under {
            push(
                Rule::Overdue,
                format!("overdue:{}", inv.id),
                format!(
                    "{} {days} days overdue (rule > {})",
                    inv.document, settings.overdue_days
                ),
            );
        }
    }
    if let Some(limit) = facts.credit_limit.filter(|l| !l.is_zero()) {
        let limit = limit.as_decimal();
        let used = facts.credit_used;
        if used * Decimal::from(100) > limit * Decimal::from(settings.over_limit_percent) {
            let percent = (used * Decimal::from(100) / limit).floor();
            push(
                Rule::OverLimit,
                "over_limit".into(),
                format!(
                    "credit used {} is {percent}% of the limit {} (rule > {}%)",
                    kes(used),
                    kes(limit),
                    settings.over_limit_percent
                ),
            );
        }
    }
    let since = today - Duration::days(settings.bounced_cheque_days);
    for c in &facts.bounced_cheques {
        if c.bounced_on > since && c.bounced_on <= today {
            push(
                Rule::BouncedCheque,
                format!("bounced:{}", c.id),
                format!(
                    "cheque {} of {} bounced on {} (rule: within {} days)",
                    c.document,
                    kes(c.amount.as_decimal()),
                    c.bounced_on,
                    settings.bounced_cheque_days
                ),
            );
        }
    }
    for p in &facts.broken_promises {
        push(
            Rule::BrokenPromise,
            format!("promise:{}", p.id),
            format!(
                "promise to pay {} by {} broken",
                kes(p.amount.as_decimal()),
                p.due_date
            ),
        );
    }
    let mut out = Evaluation::default();
    for f in found {
        match f.mode {
            RuleMode::Hold => {
                let covered = grace.is_some_and(|g| today <= g.until && g.known.contains(&f.key));
                if covered {
                    out.waived.push(f);
                } else {
                    out.holds.push(f);
                }
            }
            RuleMode::Warn => out.warnings.push(f),
            RuleMode::Off => {}
        }
    }
    out
}

/// What the rules do to the customer's status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Hold { reason: String },
    Release { reason: String },
    Leave,
}

fn clip(text: String) -> String {
    if text.chars().count() <= MAX_REASON_CHARS {
        return text;
    }
    let mut cut: String = text.chars().take(MAX_REASON_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// The reason written on an auto-hold: "Auto-hold: INV-2026-00141 66 days overdue (rule > 60)".
pub fn hold_reason(holds: &[Finding]) -> String {
    let texts: Vec<&str> = holds.iter().map(|f| f.text.as_str()).collect();
    clip(format!("Auto-hold: {}", texts.join("; ")))
}

/// Holds an active customer when a rule holds; releases the rules' own hold when nothing holds
/// any more (and `release_when_clear`); leaves a block and a person's hold alone.
pub fn decide(
    status: CustomerStatus,
    source: StatusSource,
    evaluation: &Evaluation,
    settings: &CreditControl,
) -> Decision {
    match (status, source) {
        (CustomerStatus::Active, _) if !evaluation.holds.is_empty() => Decision::Hold {
            reason: hold_reason(&evaluation.holds),
        },
        (CustomerStatus::OnHold, StatusSource::CreditRule)
            if evaluation.holds.is_empty() && settings.release_when_clear =>
        {
            Decision::Release {
                reason: if evaluation.exempt {
                    "Auto-release: the customer is exempt from the credit rules".into()
                } else {
                    "Auto-release: no credit rule holds any more".into()
                },
            }
        }
        _ => Decision::Leave,
    }
}

// ---------------------------------------------------------------------------
// Suggested limit
// ---------------------------------------------------------------------------

/// A customer's paying record for the suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentRecord {
    /// Months since the first invoice, up to the months looked at.
    pub months_of_history: i64,
    /// Invoiced (gross) over those months.
    pub invoiced: Money,
    /// Average days from invoice to payment, over paid invoices; `None` when none is paid.
    pub average_days_to_pay: Option<Decimal>,
    /// The customer's terms in days; `None` for a cash customer.
    pub terms_days: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Suggestion {
    /// A cash customer gets no credit.
    CashCustomer,
    /// Fewer months of history than `min_months`.
    NotEnoughHistory { months: i64 },
    Limit {
        amount: Money,
        /// One step lower for slow payment.
        slow_payer: bool,
    },
}

/// The suggested credit limit (rule 3).
pub fn suggested_limit(record: &PaymentRecord, rule: &SuggestedLimitRule) -> Suggestion {
    let Some(terms) = record.terms_days.filter(|t| *t > 0) else {
        return Suggestion::CashCustomer;
    };
    let months = record.months_of_history.min(rule.months);
    if months < rule.min_months {
        return Suggestion::NotEnoughHistory {
            months: record.months_of_history,
        };
    }
    let monthly = record.invoiced.as_decimal() / Decimal::from(months);
    let exposure = monthly * Decimal::from(terms) / Decimal::from(30) * rule.cover;
    let step = rule.round_to.as_decimal();
    let mut steps = (exposure / step).ceil();
    let slow_payer = record
        .average_days_to_pay
        .is_some_and(|d| d > Decimal::from(terms + rule.slow_days));
    if slow_payer && steps > Decimal::ZERO {
        steps -= Decimal::ONE;
    }
    let amount = Money::from_decimal("limit", steps * step).unwrap_or(Money::ZERO);
    Suggestion::Limit { amount, slow_payer }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    fn settings() -> CreditControl {
        CreditControl::parse("", &CreditControl::sample()).expect("sample is valid")
    }

    fn m(s: &str) -> Money {
        Money::parse("m", s).expect("money")
    }

    fn facts() -> Facts {
        Facts {
            customer: CustomerId::from_uuid(Uuid::from_u128(1)),
            open_invoices: vec![],
            credit_limit: None,
            credit_used: Decimal::ZERO,
            bounced_cheques: vec![],
            broken_promises: vec![],
        }
    }

    fn invoice(n: u128, due: Date, balance: &str) -> OpenInvoice {
        OpenInvoice {
            id: Uuid::from_u128(n),
            document: format!("INV-2026-{n:05}"),
            due_date: due,
            balance_due: m(balance),
        }
    }

    const TODAY: Date = date!(2026 - 12 - 10);

    #[test]
    fn the_sample_reads_back_exactly() {
        let s = settings();
        assert_eq!(s.to_input(), CreditControl::sample());
        assert_eq!(s.run_at, (6, 0));
        assert_eq!(s.write_off_vat, WriteOffVat::Gross);
    }

    #[test]
    fn bad_values_are_named() {
        let mut input = CreditControl::sample();
        input.overdue.days = 0;
        input.overdue.ignore_under = "-5".into();
        input.run_at = "6am".into();
        input.suggested_limit.min_months = 20;
        input.suggested_limit.cover = "0.5".into();
        let dup = Uuid::from_u128(9);
        input.exempt = vec![
            ExemptInput {
                customer_id: dup,
                reason: "Government".into(),
            },
            ExemptInput {
                customer_id: dup,
                reason: " ".into(),
            },
        ];
        let fields: Vec<String> = CreditControl::parse("value.", &input)
            .expect_err("refused")
            .into_iter()
            .map(|e| e.field)
            .collect();
        assert_eq!(
            fields,
            [
                "value.overdue.days",
                "value.overdue.ignore_under",
                "value.exempt[1].reason",
                "value.exempt[1].customer_id",
                "value.run_at",
                "value.suggested_limit.cover",
                "value.suggested_limit.min_months",
            ]
        );
    }

    #[test]
    fn overdue_past_sixty_days_holds_and_small_amounts_are_ignored() {
        let s = settings();
        let mut f = facts();
        // Due 2026-10-11: 60 days on 2026-12-10, not past the rule; 61 the next day.
        f.open_invoices = vec![
            invoice(141, date!(2026 - 10 - 11), "5000.00"),
            invoice(142, date!(2026 - 9 - 1), "999.99"),
        ];
        let e = evaluate(&f, &s, TODAY, None);
        assert!(e.holds.is_empty(), "{e:?}");
        let e = evaluate(&f, &s, date!(2026 - 12 - 11), None);
        assert_eq!(e.holds.len(), 1);
        assert_eq!(
            e.holds[0].text,
            "INV-2026-00141 61 days overdue (rule > 60)"
        );
        assert_eq!(
            decide(CustomerStatus::Active, StatusSource::Person, &e, &s),
            Decision::Hold {
                reason: "Auto-hold: INV-2026-00141 61 days overdue (rule > 60)".into()
            }
        );
    }

    #[test]
    fn over_limit_and_bounced_cheques_hold_broken_promises_warn() {
        let s = settings();
        let mut f = facts();
        f.credit_limit = Some(m("100000"));
        f.credit_used = Decimal::from(110_000);
        assert!(
            evaluate(&f, &s, TODAY, None).holds.is_empty(),
            "110% is not past 110%"
        );
        f.credit_used = Decimal::from(112_500);
        f.bounced_cheques = vec![
            BouncedCheque {
                id: Uuid::from_u128(7),
                document: "RCP-2026-00007".into(),
                bounced_on: date!(2026 - 9 - 12),
                amount: m("20000"),
            },
            BouncedCheque {
                id: Uuid::from_u128(8),
                document: "RCP-2026-00008".into(),
                bounced_on: date!(2026 - 9 - 11),
                amount: m("1"),
            },
        ];
        f.broken_promises = vec![BrokenPromise {
            id: Uuid::from_u128(3),
            due_date: date!(2026 - 12 - 5),
            amount: m("5000"),
        }];
        let e = evaluate(&f, &s, TODAY, None);
        let keys: Vec<&str> = e.holds.iter().map(|h| h.key.as_str()).collect();
        assert_eq!(
            keys,
            ["over_limit", "bounced:00000000-0000-0000-0000-000000000007"],
            "a cheque bounced 90 days ago is outside 'within 90 days'"
        );
        assert_eq!(
            e.holds[0].text,
            "credit used KES 112,500.00 is 112% of the limit KES 100,000.00 (rule > 110%)"
        );
        assert_eq!(e.warnings.len(), 1);
        assert_eq!(e.warnings[0].rule, Rule::BrokenPromise);
        // Warn only: no status change.
        let warn_only = Evaluation {
            warnings: e.warnings.clone(),
            ..Evaluation::default()
        };
        assert_eq!(
            decide(CustomerStatus::Active, StatusSource::Person, &warn_only, &s),
            Decision::Leave
        );
    }

    #[test]
    fn a_rule_turned_to_warn_or_off_never_holds() {
        let mut input = CreditControl::sample();
        input.overdue.mode = RuleMode::Warn;
        input.over_limit.mode = RuleMode::Off;
        let s = CreditControl::parse("", &input).expect("valid");
        let mut f = facts();
        f.open_invoices = vec![invoice(1, date!(2026 - 1 - 1), "50000")];
        f.credit_limit = Some(m("1000"));
        f.credit_used = Decimal::from(50_000);
        let e = evaluate(&f, &s, TODAY, None);
        assert!(e.holds.is_empty());
        assert_eq!(e.warnings.len(), 1, "overdue warns; over limit is off");
    }

    #[test]
    fn exempt_customers_are_never_held_and_their_auto_hold_is_released() {
        let mut input = CreditControl::sample();
        input.exempt = vec![ExemptInput {
            customer_id: Uuid::from_u128(1),
            reason: "County government: pays late by law".into(),
        }];
        let s = CreditControl::parse("", &input).expect("valid");
        let mut f = facts();
        f.open_invoices = vec![invoice(1, date!(2026 - 1 - 1), "50000")];
        let e = evaluate(&f, &s, TODAY, None);
        assert!(e.exempt && e.holds.is_empty());
        assert!(matches!(
            decide(CustomerStatus::OnHold, StatusSource::CreditRule, &e, &s),
            Decision::Release { .. }
        ));
    }

    #[test]
    fn blocks_and_a_persons_hold_are_never_touched() {
        let s = settings();
        let mut f = facts();
        f.open_invoices = vec![invoice(1, date!(2026 - 1 - 1), "50000")];
        let holding = evaluate(&f, &s, TODAY, None);
        let clear = evaluate(&facts(), &s, TODAY, None);
        for (status, source, e) in [
            (CustomerStatus::Blocked, StatusSource::Person, &holding),
            (CustomerStatus::Blocked, StatusSource::Person, &clear),
            (CustomerStatus::OnHold, StatusSource::Person, &clear),
            (CustomerStatus::OnHold, StatusSource::CreditRule, &holding),
        ] {
            assert_eq!(decide(status, source, e, &s), Decision::Leave);
        }
        assert!(matches!(
            decide(CustomerStatus::OnHold, StatusSource::CreditRule, &clear, &s),
            Decision::Release { .. }
        ));
        let mut keep = CreditControl::sample();
        keep.release_when_clear = false;
        let keep = CreditControl::parse("", &keep).expect("valid");
        assert_eq!(
            decide(
                CustomerStatus::OnHold,
                StatusSource::CreditRule,
                &clear,
                &keep
            ),
            Decision::Leave
        );
    }

    #[test]
    fn after_a_persons_release_only_a_new_fact_holds_within_the_grace() {
        let s = settings();
        let mut f = facts();
        f.open_invoices = vec![invoice(1, date!(2026 - 9 - 1), "50000")];
        let released = date!(2026 - 12 - 8);
        let known: BTreeSet<String> = evaluate(&f, &s, released, None)
            .holds
            .into_iter()
            .map(|h| h.key)
            .collect();
        let grace = Grace::new(released, s.release_grace_days, known);
        // Within 7 days the same invoice does not hold again.
        let e = evaluate(&f, &s, TODAY, Some(&grace));
        assert!(e.holds.is_empty());
        assert_eq!(e.waived.len(), 1);
        // A new invoice past the rule does.
        f.open_invoices
            .push(invoice(2, date!(2026 - 9 - 15), "2000"));
        let e = evaluate(&f, &s, TODAY, Some(&grace));
        assert_eq!(e.holds.len(), 1);
        assert_eq!(e.holds[0].key, format!("overdue:{}", Uuid::from_u128(2)));
        // After the grace, the old one holds again too.
        let e = evaluate(&f, &s, date!(2026 - 12 - 16), Some(&grace));
        assert_eq!(e.holds.len(), 2);
    }

    #[test]
    fn long_reasons_are_clipped_to_the_status_reason_limit() {
        let s = settings();
        let mut f = facts();
        f.open_invoices = (1..=40)
            .map(|n| invoice(n, date!(2026 - 1 - 1), "5000"))
            .collect();
        let e = evaluate(&f, &s, TODAY, None);
        let reason = hold_reason(&e.holds);
        assert_eq!(reason.chars().count(), MAX_REASON_CHARS);
        assert!(reason.ends_with('…'));
    }

    fn record(months: i64, invoiced: &str, days: Option<i64>, terms: Option<i64>) -> PaymentRecord {
        PaymentRecord {
            months_of_history: months,
            invoiced: m(invoiced),
            average_days_to_pay: days.map(Decimal::from),
            terms_days: terms,
        }
    }

    #[test]
    fn suggested_limits() {
        let rule = settings().suggested_limit;
        // 1,200,000 over 12 months on 30 days: 100,000 a month x 1.2 = 120,000.
        assert_eq!(
            suggested_limit(&record(12, "1200000", Some(30), Some(30)), &rule),
            Suggestion::Limit {
                amount: m("120000"),
                slow_payer: false
            }
        );
        // Rounded up to 10,000: 1,000,000 / 12 x 1.2 = 100,000.00 exactly; 1,000,001 rounds up.
        assert_eq!(
            suggested_limit(&record(12, "1000001", Some(30), Some(30)), &rule),
            Suggestion::Limit {
                amount: m("110000"),
                slow_payer: false
            }
        );
        // Paying 46 days on 30-day terms (more than 15 late): one step lower.
        assert_eq!(
            suggested_limit(&record(12, "1200000", Some(46), Some(30)), &rule),
            Suggestion::Limit {
                amount: m("110000"),
                slow_payer: true
            }
        );
        // 45 days is not more than terms + 15.
        assert!(matches!(
            suggested_limit(&record(12, "1200000", Some(45), Some(30)), &rule),
            Suggestion::Limit {
                slow_payer: false,
                ..
            }
        ));
        // Four months of history: averaged over four, not twelve.
        assert_eq!(
            suggested_limit(&record(4, "400000", None, Some(30)), &rule),
            Suggestion::Limit {
                amount: m("120000"),
                slow_payer: false
            }
        );
        assert_eq!(
            suggested_limit(&record(2, "400000", None, Some(30)), &rule),
            Suggestion::NotEnoughHistory { months: 2 }
        );
        assert_eq!(
            suggested_limit(&record(12, "400000", None, None), &rule),
            Suggestion::CashCustomer
        );
    }
}
