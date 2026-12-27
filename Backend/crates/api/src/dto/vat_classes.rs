//! Product VAT classes (plan `finance-revision` 10B, F4).

use medina_application::ports::vat_classes::{UnclassifiedProduct, VatClassRecord, VatClassSales};
use medina_application::vat_classes::VatClassInput;
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

fn day(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// One product's class as proposed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VatClassProposalRequest {
    pub product_id: Uuid,
    /// `exempt`, `zero_rated` or `standard`.
    #[schema(example = "exempt")]
    pub vat_class: String,
    /// The customs tariff code the class is read from; dots and spaces are dropped.
    #[schema(example = "3004.90")]
    pub hs_code: String,
    pub kra_item_code: Option<String>,
    /// Why this class: the HS code and the schedule it falls under.
    #[schema(example = "HS 3004.90, VAT Act First Schedule Part I")]
    pub reason: String,
    /// Default today (Nairobi).
    #[schema(example = "2027-01-01")]
    pub valid_from: Option<String>,
}

impl From<&VatClassProposalRequest> for VatClassInput {
    fn from(r: &VatClassProposalRequest) -> Self {
        Self {
            product_id: r.product_id,
            vat_class: r.vat_class.clone(),
            hs_code: Some(r.hs_code.clone()),
            kra_item_code: r.kra_item_code.clone(),
            reason: Some(r.reason.clone()),
            valid_from: r.valid_from.clone(),
        }
    }
}

/// One product's class or many: all are saved or none.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProposeVatClassesRequest {
    /// 1-500.
    pub proposals: Vec<VatClassProposalRequest>,
}

/// Approve, reject or withdraw a proposal.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DecideVatClassRequest {
    /// `approve`, `reject` (with a note) or `withdraw` (the proposer).
    #[schema(example = "approve")]
    pub action: String,
    pub expected_version: i32,
    pub note: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VatClassDto {
    pub id: Uuid,
    pub product_id: Uuid,
    pub product_name: String,
    /// `exempt`, `zero_rated` or `standard`.
    pub vat_class: String,
    /// How documents name it: `Exempt`, `Zero-rated` or `Standard`.
    pub vat_class_label: String,
    pub hs_code: String,
    pub kra_item_code: Option<String>,
    pub reason: String,
    pub valid_from: String,
    /// `proposed`, `approved`, `rejected` or `withdrawn`.
    pub status: String,
    pub proposed_by: Uuid,
    pub proposed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub proposed_at: OffsetDateTime,
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_note: Option<String>,
    pub version: i32,
}

impl From<VatClassRecord> for VatClassDto {
    fn from(r: VatClassRecord) -> Self {
        Self {
            id: r.id,
            product_id: r.product_id,
            product_name: r.product_name,
            vat_class: r.vat_class.as_str().to_owned(),
            vat_class_label: r.vat_class.label().to_owned(),
            hs_code: r.hs_code,
            kra_item_code: r.kra_item_code,
            reason: r.reason,
            valid_from: day(r.valid_from),
            status: r.status.as_str().to_owned(),
            proposed_by: r.proposed_by.as_uuid(),
            proposed_by_name: r.proposed_by_name,
            proposed_at: r.proposed_at,
            decided_by: r.decided_by.map(|u| u.as_uuid()),
            decided_by_name: r.decided_by_name,
            decided_at: r.decided_at,
            decision_note: r.decision_note,
            version: r.version,
        }
    }
}

/// An approved product with no approved class today.
#[derive(Debug, Serialize, ToSchema)]
pub struct UnclassifiedProductDto {
    pub product_id: Uuid,
    pub product_name: String,
    /// The class waiting for a second person's decision, if any.
    pub proposed: Option<String>,
}

impl From<UnclassifiedProduct> for UnclassifiedProductDto {
    fn from(p: UnclassifiedProduct) -> Self {
        Self {
            product_id: p.product_id,
            product_name: p.product_name,
            proposed: p.proposed.map(|c| c.as_str().to_owned()),
        }
    }
}

/// Issued sales of one VAT treatment.
#[derive(Debug, Serialize, ToSchema)]
pub struct VatClassSalesRowDto {
    /// `vat_standard`, `vat_zero` or `vat_exempt`.
    pub tax_kind: String,
    /// `Standard`, `Zero-rated` or `Exempt`.
    pub label: String,
    pub lines: i64,
    pub net: String,
    pub vat: String,
    pub gross: String,
}

impl From<VatClassSales> for VatClassSalesRowDto {
    fn from(s: VatClassSales) -> Self {
        let label = match s.tax_kind.as_str() {
            "vat_exempt" => "Exempt",
            "vat_zero" => "Zero-rated",
            _ => "Standard",
        };
        Self {
            label: label.to_owned(),
            tax_kind: s.tax_kind,
            lines: s.lines,
            net: format!("{:.2}", s.net),
            vat: format!("{:.2}", s.vat),
            gross: format!("{:.2}", s.gross),
        }
    }
}

/// A month's issued sales by VAT treatment, for the VAT return.
#[derive(Debug, Serialize, ToSchema)]
pub struct VatClassSalesDto {
    pub from: String,
    pub to: String,
    pub rows: Vec<VatClassSalesRowDto>,
}

impl VatClassSalesDto {
    pub fn of(from: Date, to: Date, rows: Vec<VatClassSales>) -> Self {
        Self {
            from: day(from),
            to: day(to),
            rows: rows.into_iter().map(Into::into).collect(),
        }
    }
}
