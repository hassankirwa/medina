//! Payables shapes (plan `finance` phase 4.4; design P4). Money is a string with two places;
//! a balance may be negative (`-150.00`) when a supplier owes Medina.

use medina_application::payables::StatementCheck;
use medina_application::ports::payables::{AgeingRow, OpenItem};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierAgeingRowDto {
    pub supplier_id: Uuid,
    pub supplier_code: String,
    pub supplier_name: String,
    #[schema(example = "12000.00")]
    pub not_due: String,
    pub days_1_30: String,
    pub days_31_60: String,
    pub days_61_90: String,
    pub over_90: String,
    /// Payments not yet matched to a bill.
    pub unallocated: String,
    /// Bills owed less unallocated payments.
    pub balance: String,
}

impl From<AgeingRow> for SupplierAgeingRowDto {
    fn from(r: AgeingRow) -> Self {
        Self {
            supplier_id: r.supplier_id.as_uuid(),
            supplier_code: r.supplier_code,
            supplier_name: r.supplier_name,
            not_due: r.not_due.to_string(),
            days_1_30: r.days_1_30.to_string(),
            days_31_60: r.days_31_60.to_string(),
            days_61_90: r.days_61_90.to_string(),
            over_90: r.over_90.to_string(),
            unallocated: r.unallocated.to_string(),
            balance: format!("{:.2}", r.balance),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierAgeingDto {
    pub as_of: String,
    pub rows: Vec<SupplierAgeingRowDto>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SupplierAgeingQuery {
    /// `YYYY-MM-DD`; today (Nairobi) when left out.
    pub as_of: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierOpenItemDto {
    pub entry_id: Uuid,
    pub entry_code: String,
    pub entry_date: String,
    pub due_date: Option<String>,
    /// `bill` (owed to the supplier) or `payment` (paid, not yet matched to a bill).
    pub kind: String,
    /// The bill's number, or the payment's description.
    pub reference: Option<String>,
    pub supplier_invoice: Option<String>,
    pub amount: String,
    pub balance_due: String,
}

impl From<OpenItem> for SupplierOpenItemDto {
    fn from(i: OpenItem) -> Self {
        Self {
            entry_id: i.entry_id.as_uuid(),
            entry_code: i.entry_code,
            entry_date: i.entry_date.to_string(),
            due_date: i.due_date.map(|d| d.to_string()),
            kind: i.kind,
            reference: i.reference,
            supplier_invoice: i.supplier_invoice,
            amount: i.amount.to_string(),
            balance_due: i.balance_due.to_string(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierStatementCheckDto {
    pub supplier_id: Uuid,
    pub supplier_code: String,
    pub supplier_name: String,
    pub our_balance: String,
    pub statement_balance: Option<String>,
    /// Statement less ours: above zero, the supplier claims more than Medina has recorded.
    pub difference: Option<String>,
    pub items: Vec<SupplierOpenItemDto>,
}

impl From<StatementCheck> for SupplierStatementCheckDto {
    fn from(c: StatementCheck) -> Self {
        Self {
            supplier_id: c.supplier_id.as_uuid(),
            supplier_code: c.supplier_code,
            supplier_name: c.supplier_name,
            our_balance: format!("{:.2}", c.our_balance),
            statement_balance: c.statement_balance.map(|s| format!("{s:.2}")),
            difference: c.difference.map(|d| format!("{d:.2}")),
            items: c.items.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SupplierStatementQuery {
    /// The balance on the supplier's statement, such as `12500.00` (negative when they owe
    /// Medina).
    pub statement_balance: Option<String>,
}
