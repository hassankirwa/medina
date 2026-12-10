//! Payables reads (plan `finance` phase 4.4; design P4): what Medina owes each supplier by
//! age, and a supplier's open items to check against their statement. Sums are worked in the
//! database's `numeric` and come back as money.

use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{FinanceEntryId, OrganizationId, SupplierId};
use time::Date;

use crate::error::AppResult;

/// What is owed to one supplier, by how long past due on `as_of`. A payment not yet matched
/// to a bill lowers the balance (`unallocated`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgeingRow {
    pub supplier_id: SupplierId,
    pub supplier_code: String,
    pub supplier_name: String,
    pub not_due: Money,
    pub days_1_30: Money,
    pub days_31_60: Money,
    pub days_61_90: Money,
    pub over_90: Money,
    /// Payments and credits not yet matched to a bill.
    pub unallocated: Money,
    /// What is owed after the unallocated: negative when the supplier owes Medina.
    pub balance: Decimal,
}

/// One open item on the supplier's payables account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenItem {
    pub entry_id: FinanceEntryId,
    pub entry_code: String,
    pub entry_date: Date,
    pub due_date: Option<Date>,
    /// `bill` (a credit Medina owes) or `payment` (a debit not yet matched).
    pub kind: String,
    /// The bill's number and the supplier's invoice, or the payment's description.
    pub reference: Option<String>,
    pub supplier_invoice: Option<String>,
    pub amount: Money,
    pub balance_due: Money,
}

pub trait PayablesStore: Send + Sync {
    /// Every supplier with something open on Payables, by name.
    fn ageing(
        &self,
        organization: OrganizationId,
        as_of: Date,
    ) -> impl Future<Output = AppResult<Vec<AgeingRow>>> + Send;

    /// The supplier's open items, oldest first, and their name; `None` when the supplier
    /// isn't the organization's.
    fn open_items(
        &self,
        organization: OrganizationId,
        supplier: SupplierId,
    ) -> impl Future<Output = AppResult<Option<(String, String, Vec<OpenItem>)>>> + Send;
}
