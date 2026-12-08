//! Supplier ageing and the statement check (plan `finance` phase 4.4; design P4).
//!
//! - Ageing: what Medina owes each supplier on Payables, by days past due on a date (not due,
//!   1-30, 31-60, 61-90, over 90), less payments not yet matched to a bill.
//! - Statement check: the supplier's own balance from their statement against Medina's, the
//!   difference, and the open items that explain it.
//! - Finance, the director and the auditor read them (`finance.read`).

use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::SupplierId;
use time::Date;

use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::payables::{AgeingRow, OpenItem, PayablesStore};
use crate::supplier_bills::require_reader;

pub async fn ageing<S: PayablesStore>(
    store: &S,
    principal: &Principal,
    as_of: Date,
) -> AppResult<Vec<AgeingRow>> {
    require_reader(principal)?;
    store.ageing(principal.organization_id(), as_of).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementCheck {
    pub supplier_id: SupplierId,
    pub supplier_code: String,
    pub supplier_name: String,
    /// What Medina's books say is owed (bills less unmatched payments); may be negative.
    pub our_balance: Decimal,
    /// What the supplier's statement says, when given.
    pub statement_balance: Option<Decimal>,
    /// Statement less ours: above zero, the supplier claims more than Medina has recorded.
    pub difference: Option<Decimal>,
    pub items: Vec<OpenItem>,
}

/// The supplier's open items and, given the balance on their statement (`0.00`, may be
/// negative, at most 2 places), the difference. Requires `finance.read`.
pub async fn statement_check<S: PayablesStore>(
    store: &S,
    principal: &Principal,
    supplier: SupplierId,
    statement_balance: Option<&str>,
) -> AppResult<StatementCheck> {
    require_reader(principal)?;
    let statement = statement_balance
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            let (negative, digits) = raw.strip_prefix('-').map_or((false, raw), |d| (true, d));
            Money::parse("statement_balance", digits)
                .map(|m| {
                    if negative {
                        -m.as_decimal()
                    } else {
                        m.as_decimal()
                    }
                })
                .map_err(|_| {
                    AppError::field(
                        "statement_balance",
                        "must be an amount such as 12500.00, at most 2 places",
                    )
                })
        })
        .transpose()?;
    let (code, name, items) = store
        .open_items(principal.organization_id(), supplier)
        .await?
        .ok_or(AppError::NotFound("supplier"))?;
    let ours = items.iter().fold(Decimal::ZERO, |t, i| {
        if i.kind == "bill" {
            t + i.balance_due.as_decimal()
        } else {
            t - i.balance_due.as_decimal()
        }
    });
    Ok(StatementCheck {
        supplier_id: supplier,
        supplier_code: code,
        supplier_name: name,
        our_balance: ours,
        statement_balance: statement,
        difference: statement.map(|s| s - ours),
        items,
    })
}
