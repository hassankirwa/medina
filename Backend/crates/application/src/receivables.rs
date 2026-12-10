//! Customer statements and receivables ageing (plan `finance` phase 5.4; designs F9, F9p,
//! F9a, F10).
//!
//! - Statement: a customer's posted lines on Receivables for a period, with the balance
//!   brought forward, a running balance and the closing balance; then the age of what is open
//!   and the payments not yet matched. Built from posted entries only.
//! - Ageing: what each customer owes by days past due (not due, 1-30, 31-60, 61-90, over 90),
//!   less payments not yet matched to an invoice; with the last payment and how long the
//!   customer takes to pay.
//! - Finance, the director and the auditor read them (`finance.read`).
//! - Credit profile (plan `finance` 8.6; design F10b): exposure and ageing, how the customer
//!   pays (average days to pay, invoices paid late in 12 months, the last payment, a bounced
//!   one included, the oldest overdue invoice), the current promise, what the credit rules
//!   found, the suggested limit (when a credit control value is in force) and the hold history.
//!   BD-51: finance readers and credit staff (`customers.credit.manage`,
//!   `customers.credit.approve`) only.

use medina_domain::finance::credit_control::{self, PaymentRecord, Suggestion};
use medina_domain::sales::customers::PaymentTerms;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, CustomerId};
use time::Date;

use crate::credit_rules::today_in_nairobi;
use crate::error::{AppError, AppResult};
use crate::finance_settings::effective_credit_control;
use crate::identity::Principal;
use crate::ports::collections::{
    CollectionsStore, PaymentBehaviour, Promise, StatusChange, StoredRuleState,
};
use crate::ports::credit::{CreditFigures, CreditStore};
use crate::ports::customers::{Customer, CustomerStore};
use crate::ports::receivables::{
    AccountLine, ReceivablesAgeingRow, ReceivablesStore, StatementCustomer,
};
use crate::ports::settings::SettingsStore;
use crate::supplier_bills::require_reader;

/// The longest statement period, in days.
pub const MAX_PERIOD_DAYS: i64 = 366;

pub async fn ageing<S: ReceivablesStore>(
    store: &S,
    principal: &Principal,
    as_of: Date,
    branch: Option<BranchId>,
) -> AppResult<Vec<ReceivablesAgeingRow>> {
    require_reader(principal)?;
    store
        .receivables_ageing(principal.organization_id(), as_of, branch)
        .await
}

/// A statement line with the balance after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementLine {
    pub line: AccountLine,
    pub balance: Decimal,
}

/// What is open on `as_of`, by age.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpenAgeing {
    pub not_due: Decimal,
    pub days_1_30: Decimal,
    pub days_31_60: Decimal,
    pub days_61_90: Decimal,
    pub over_90: Decimal,
    /// Payments and credits not yet matched to an invoice.
    pub unallocated: Decimal,
}

impl OpenAgeing {
    /// Invoices open less unallocated payments.
    pub fn total(&self) -> Decimal {
        self.not_due + self.days_1_30 + self.days_31_60 + self.days_61_90 + self.over_90
            - self.unallocated
    }

    fn add(&mut self, item: &AccountLine, as_of: Date) {
        let open = item.balance_due.as_decimal();
        if item.credit.is_zero() {
            let due = item.due_date.unwrap_or(item.date);
            let late = (as_of - due).whole_days();
            let band = match late {
                i64::MIN..=0 => &mut self.not_due,
                1..=30 => &mut self.days_1_30,
                31..=60 => &mut self.days_31_60,
                61..=90 => &mut self.days_61_90,
                _ => &mut self.over_90,
            };
            *band += open;
        } else {
            self.unallocated += open;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub customer: StatementCustomer,
    pub from: Date,
    pub to: Date,
    pub opening: Decimal,
    pub lines: Vec<StatementLine>,
    pub closing: Decimal,
    /// What is open today, aged on `to`.
    pub ageing: OpenAgeing,
    /// Invoices still owed, oldest due first.
    pub open_invoices: Vec<AccountLine>,
    /// Payments and credits not yet matched.
    pub unmatched: Vec<AccountLine>,
}

/// The customer's statement from `from` to `to` (both included, at most a year). Requires
/// `finance.read`.
pub async fn statement<S: ReceivablesStore>(
    store: &S,
    principal: &Principal,
    customer: CustomerId,
    from: Date,
    to: Date,
) -> AppResult<Statement> {
    require_reader(principal)?;
    if to < from {
        return Err(AppError::field("to", "is before from"));
    }
    if (to - from).whole_days() >= MAX_PERIOD_DAYS {
        return Err(AppError::field("from", "a statement covers at most a year"));
    }
    let data = store
        .statement(principal.organization_id(), customer, from, to)
        .await?
        .ok_or(AppError::NotFound("customer"))?;
    Ok(build(
        data.customer,
        from,
        to,
        data.opening,
        data.lines,
        data.open,
    ))
}

fn money(d: Decimal) -> Decimal {
    let mut d = d;
    d.rescale(2);
    d
}

fn build(
    customer: StatementCustomer,
    from: Date,
    to: Date,
    opening: Decimal,
    lines: Vec<AccountLine>,
    open: Vec<AccountLine>,
) -> Statement {
    let mut balance = money(opening);
    let lines = lines
        .into_iter()
        .map(|line| {
            balance += line.debit.as_decimal() - line.credit.as_decimal();
            StatementLine {
                line,
                balance: money(balance),
            }
        })
        .collect();
    let mut ageing = OpenAgeing::default();
    for item in &open {
        ageing.add(item, to);
    }
    let (unmatched, open_invoices) = open.into_iter().partition(|i| !i.credit.is_zero());
    Statement {
        customer,
        from,
        to,
        opening: money(opening),
        lines,
        closing: money(balance),
        ageing: OpenAgeing {
            not_due: money(ageing.not_due),
            days_1_30: money(ageing.days_1_30),
            days_31_60: money(ageing.days_31_60),
            days_61_90: money(ageing.days_61_90),
            over_90: money(ageing.over_90),
            unallocated: money(ageing.unallocated),
        },
        open_invoices,
        unmatched,
    }
}

/// The customer's terms in days; `None` for a cash customer.
pub fn terms_days(terms: PaymentTerms) -> Option<i64> {
    match terms {
        PaymentTerms::Cash => None,
        PaymentTerms::Days7 => Some(7),
        PaymentTerms::Days14 => Some(14),
        PaymentTerms::Days30 => Some(30),
        PaymentTerms::Days60 => Some(60),
    }
}

/// A customer's credit profile (F10b).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditProfile {
    pub as_of: Date,
    pub customer: Customer,
    pub terms_days: Option<i64>,
    /// Limit, balance (with its age bands), open orders: the credit figures.
    pub figures: CreditFigures,
    pub behaviour: PaymentBehaviour,
    /// The customer's current promise to pay.
    pub promise: Option<Promise>,
    /// The credit rules' last findings; `None` before their first run.
    pub rules: Option<StoredRuleState>,
    /// From the credit control value in force; `None` without one.
    pub suggestion: Option<Suggestion>,
    pub record: PaymentRecord,
    /// Newest first, at most 20.
    pub history: Vec<StatusChange>,
}

/// The credit profile of a customer on today's date (Nairobi). Finance readers and credit
/// staff only (BD-51).
pub async fn credit_profile<S>(
    store: &S,
    principal: &Principal,
    customer: CustomerId,
) -> AppResult<CreditProfile>
where
    S: CollectionsStore + CreditStore + CustomerStore + SettingsStore,
{
    if !crate::credit::reads_detail(principal) {
        require_reader(principal)?;
    }
    let org = principal.organization_id();
    let c = store
        .get_customer(org, customer)
        .await?
        .ok_or(AppError::NotFound("customer"))?;
    let as_of = today_in_nairobi();
    let figures = store
        .credit_figures(org, &[customer])
        .await?
        .remove(&customer)
        .unwrap_or_default();
    let settings = effective_credit_control(store, org).await?;
    // The months the suggestion looks at (rule 3); 12 before a value is approved.
    let months = settings.as_ref().map_or(12, |s| s.suggested_limit.months);
    let behaviour = store
        .payment_behaviour(org, customer, as_of, months)
        .await?;
    let promise = store
        .promises(org, customer, as_of, 1)
        .await?
        .into_iter()
        .next();
    let terms = terms_days(c.payment_terms);
    let record = PaymentRecord {
        months_of_history: behaviour.months_of_history,
        invoiced: behaviour.invoiced,
        average_days_to_pay: behaviour.average_days_to_pay,
        terms_days: terms,
    };
    let suggestion = settings.map(|s| credit_control::suggested_limit(&record, &s.suggested_limit));
    Ok(CreditProfile {
        as_of,
        terms_days: terms,
        figures,
        behaviour,
        promise,
        rules: store.rule_state(org, customer).await?,
        suggestion,
        record,
        history: store.status_history(org, customer, 20).await?,
        customer: c,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::receivables::LineKind;
    use medina_domain::finance::money::Money;
    use medina_domain::shared::ids::{FinanceEntryId, FinanceLineId};
    use time::macros::date;

    fn m(s: &str) -> Money {
        Money::parse("amount", s).expect("money")
    }

    fn line(date: Date, due: Option<Date>, debit: &str, credit: &str, open: &str) -> AccountLine {
        AccountLine {
            line_id: FinanceLineId::new(),
            entry_id: FinanceEntryId::new(),
            entry_code: "JE-2026-00001".into(),
            date,
            due_date: due,
            kind: if debit == "0" {
                LineKind::Payment
            } else {
                LineKind::Invoice
            },
            document: "INV-0168".into(),
            detail: None,
            debit: m(debit),
            credit: m(credit),
            balance_due: m(open),
        }
    }

    fn customer() -> StatementCustomer {
        StatementCustomer {
            id: CustomerId::new(),
            code: "CUS-00118".into(),
            name: "Coast Care Pharmacy".into(),
            contact_name: None,
            phone: None,
            email: None,
        }
    }

    #[test]
    fn running_balance_starts_from_the_opening() {
        let s = build(
            customer(),
            date!(2026 - 11 - 01),
            date!(2026 - 12 - 10),
            Decimal::from_str_exact("57400.00").unwrap(),
            vec![
                line(date!(2026 - 11 - 10), None, "0", "20000.00", "0"),
                line(date!(2026 - 11 - 21), None, "11400.00", "0", "0"),
            ],
            Vec::new(),
        );
        assert_eq!(s.lines[0].balance.to_string(), "37400.00");
        assert_eq!(s.lines[1].balance.to_string(), "48800.00");
        assert_eq!(s.closing.to_string(), "48800.00");
    }

    #[test]
    fn open_items_age_by_due_date_on_the_last_day() {
        let to = date!(2026 - 12 - 10);
        let s = build(
            customer(),
            date!(2026 - 11 - 01),
            to,
            Decimal::ZERO,
            Vec::new(),
            vec![
                line(
                    date!(2026 - 12 - 01),
                    Some(date!(2026 - 12 - 31)),
                    "100.00",
                    "0",
                    "100.00",
                ),
                line(
                    date!(2026 - 10 - 01),
                    Some(date!(2026 - 11 - 10)),
                    "50.00",
                    "0",
                    "40.00",
                ),
                line(
                    date!(2026 - 07 - 01),
                    Some(date!(2026 - 08 - 01)),
                    "70.00",
                    "0",
                    "70.00",
                ),
                line(date!(2026 - 12 - 05), None, "0", "30.00", "30.00"),
            ],
        );
        assert_eq!(s.ageing.not_due.to_string(), "100.00");
        assert_eq!(s.ageing.days_1_30.to_string(), "40.00");
        assert_eq!(s.ageing.over_90.to_string(), "70.00");
        assert_eq!(s.ageing.unallocated.to_string(), "30.00");
        assert_eq!(s.ageing.total().to_string(), "180.00");
        assert_eq!(s.open_invoices.len(), 3);
        assert_eq!(s.unmatched.len(), 1);
    }
}
