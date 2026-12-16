//! Supplier bill shapes (plan `finance` phase 4.1; designs P1, P2). Money and prices are
//! strings; prices are VAT-exclusive KES per order unit; dates are `YYYY-MM-DD`. Receipt and
//! order numbers are bare numbers the client formats (GRN-00211, PO-00318).

use crate::dto::finance::SideDto;
use medina_application::ports::supplier_bills::{Bill, BillLine, BillSummary, ReceiptLineFacts};
use medina_application::supplier_bills::PreviewLine;
use medina_domain::finance::bill::{self, BillStatus, LineDecision, MatchLine, MatchStatus};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BillStatusDto {
    Draft,
    AwaitingApproval,
    Approved,
    Posted,
    Cancelled,
}

impl From<BillStatus> for BillStatusDto {
    fn from(s: BillStatus) -> Self {
        match s {
            BillStatus::Draft => Self::Draft,
            BillStatus::AwaitingApproval => Self::AwaitingApproval,
            BillStatus::Approved => Self::Approved,
            BillStatus::Posted => Self::Posted,
            BillStatus::Cancelled => Self::Cancelled,
        }
    }
}

impl From<BillStatusDto> for BillStatus {
    fn from(s: BillStatusDto) -> Self {
        match s {
            BillStatusDto::Draft => Self::Draft,
            BillStatusDto::AwaitingApproval => Self::AwaitingApproval,
            BillStatusDto::Approved => Self::Approved,
            BillStatusDto::Posted => Self::Posted,
            BillStatusDto::Cancelled => Self::Cancelled,
        }
    }
}

/// How the lines match, worst first.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BillMatchDto {
    Disputed,
    Held,
    Undecided,
    Resolved,
    Matched,
}

impl From<MatchStatus> for BillMatchDto {
    fn from(s: MatchStatus) -> Self {
        match s {
            MatchStatus::Disputed => Self::Disputed,
            MatchStatus::Held => Self::Held,
            MatchStatus::Undecided => Self::Undecided,
            MatchStatus::Resolved => Self::Resolved,
            MatchStatus::Matched => Self::Matched,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LineDecisionDto {
    Accept,
    PayReceived,
    Hold,
    Dispute,
}

impl From<LineDecision> for LineDecisionDto {
    fn from(d: LineDecision) -> Self {
        match d {
            LineDecision::Accept => Self::Accept,
            LineDecision::PayReceived => Self::PayReceived,
            LineDecision::Hold => Self::Hold,
            LineDecision::Dispute => Self::Dispute,
        }
    }
}

impl LineDecisionDto {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::PayReceived => "pay_received",
            Self::Hold => "hold",
            Self::Dispute => "dispute",
        }
    }
}

/// A posted receipt line not yet billed.
#[derive(Debug, Serialize, ToSchema)]
pub struct BillReceiptLineDto {
    pub receipt_line_no: i16,
    pub order_line_no: i16,
    pub sku_id: Uuid,
    pub sku_name: String,
    #[schema(example = "box")]
    pub unit_code: String,
    pub ordered_quantity: i64,
    pub received_quantity: i64,
    /// Free goods: shown at zero, never billed.
    pub bonus_quantity: i64,
    #[schema(example = "250.00")]
    pub order_price: Option<String>,
    /// The price the goods were received at (the receipt's, else the order's).
    pub receipt_price: Option<String>,
}

/// A posted receipt of the supplier with lines left to bill.
#[derive(Debug, Serialize, ToSchema)]
pub struct UnbilledReceiptDto {
    pub goods_receipt_id: Uuid,
    pub receipt_number: i64,
    #[schema(example = "2026-12-08")]
    pub received_on: String,
    /// The supplier's delivery note or invoice number on the receipt.
    pub supplier_document: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub purchase_order_id: Uuid,
    pub order_number: i64,
    pub lines: Vec<BillReceiptLineDto>,
}

fn price(d: Option<medina_domain::shared::amount::Decimal>) -> Option<String> {
    d.map(|d| format!("{:.2}", d))
}

fn receipt_line(f: &ReceiptLineFacts) -> BillReceiptLineDto {
    BillReceiptLineDto {
        receipt_line_no: f.receipt_line_no,
        order_line_no: f.order_line_no,
        sku_id: f.sku_id,
        sku_name: f.sku_name.clone(),
        unit_code: f.unit_code.clone(),
        ordered_quantity: f.ordered,
        received_quantity: f.received,
        bonus_quantity: f.bonus,
        order_price: price(f.order_price),
        receipt_price: price(f.receipt_price),
    }
}

/// Groups receipt lines by receipt, in the order given.
pub fn unbilled(lines: Vec<ReceiptLineFacts>) -> Vec<UnbilledReceiptDto> {
    let mut out: Vec<UnbilledReceiptDto> = Vec::new();
    for f in &lines {
        match out
            .iter_mut()
            .find(|r| r.goods_receipt_id == f.goods_receipt_id)
        {
            Some(r) => r.lines.push(receipt_line(f)),
            None => out.push(UnbilledReceiptDto {
                goods_receipt_id: f.goods_receipt_id,
                receipt_number: f.receipt_number,
                received_on: f.received_on.to_string(),
                supplier_document: f.supplier_document.clone(),
                branch_id: f.branch_id.as_uuid(),
                branch_name: f.branch_name.clone(),
                purchase_order_id: f.purchase_order_id,
                order_number: f.order_number,
                lines: vec![receipt_line(f)],
            }),
        }
    }
    out
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct UnbilledQuery {
    pub supplier_id: Uuid,
}

/// One bill line: the receipt line it bills, the supplier's figures and the match.
#[derive(Debug, Serialize, ToSchema)]
pub struct BillLineDto {
    pub line_no: i16,
    pub goods_receipt_id: Uuid,
    pub receipt_number: i64,
    pub purchase_order_id: Uuid,
    pub order_number: i64,
    #[serde(flatten)]
    pub receipt: BillReceiptLineDto,
    /// As billed.
    pub quantity: i64,
    /// As billed, VAT-exclusive per unit, up to 4 places.
    #[schema(example = "262.50")]
    pub unit_price: String,
    #[schema(example = "S16")]
    pub tax_code: String,
    pub quantity_differs: bool,
    pub price_differs: bool,
    pub decision: Option<LineDecisionDto>,
    pub decision_note: Option<String>,
    /// What this line pays before VAT, after its decision, in whole cents.
    #[schema(example = "2625.00")]
    pub amount: String,
}

fn bill_line(l: &BillLine) -> BillLineDto {
    let m = MatchLine {
        ordered: l.facts.ordered,
        received: l.facts.received,
        order_price: l.facts.order_price,
        receipt_price: l.facts.receipt_price,
        quantity: l.quantity,
        unit_price: l.unit_price,
        tax_code: l.tax_code.clone(),
        decision: l.decision,
    };
    let (q, p) = m.paid();
    BillLineDto {
        line_no: l.line_no,
        goods_receipt_id: l.facts.goods_receipt_id,
        receipt_number: l.facts.receipt_number,
        purchase_order_id: l.facts.purchase_order_id,
        order_number: l.facts.order_number,
        receipt: receipt_line(&l.facts),
        quantity: l.quantity,
        unit_price: if l.unit_price.normalize().scale() <= 2 {
            format!("{:.2}", l.unit_price)
        } else {
            l.unit_price.normalize().to_string()
        },
        tax_code: l.tax_code.clone(),
        quantity_differs: m.quantity_differs(),
        price_differs: m.price_differs(),
        decision: l.decision.map(Into::into),
        decision_note: l.decision_note.clone(),
        amount: format!(
            "{:.2}",
            bill::cents(medina_domain::shared::amount::Decimal::from(q) * p)
        ),
    }
}

/// One line of the entry the bill would post (the Accounting panel).
#[derive(Debug, Serialize, ToSchema)]
pub struct PreviewLineDto {
    #[schema(example = "5000")]
    pub account_code: String,
    pub account_name: String,
    pub side: SideDto,
    #[schema(example = "2500.00")]
    pub amount: String,
    pub tax_code: Option<String>,
}

impl From<PreviewLine> for PreviewLineDto {
    fn from(l: PreviewLine) -> Self {
        Self {
            account_code: l.account_code,
            account_name: l.account_name,
            side: l.side.into(),
            amount: l.amount.to_string(),
            tax_code: l.tax_code,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BillDto {
    pub id: Uuid,
    /// BILL-2026-00054 once posted; null before.
    pub code: Option<String>,
    pub supplier_id: Uuid,
    pub supplier_code: String,
    pub supplier_name: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    #[schema(example = "GSK-INV-77812")]
    pub supplier_invoice: String,
    #[schema(example = "2026-12-08")]
    pub bill_date: String,
    #[schema(example = "2026-12-08")]
    pub due_date: String,
    pub notes: Option<String>,
    pub status: BillStatusDto,
    pub match_status: BillMatchDto,
    /// Lines that differ from their receipt.
    pub exception_count: i16,
    /// Before VAT.
    #[schema(example = "2625.00")]
    pub goods_total: String,
    #[schema(example = "420.00")]
    pub tax_total: String,
    #[schema(example = "3045.00")]
    pub total: String,
    /// Still owed on a posted bill.
    pub balance_due: Option<String>,
    pub entry_id: Option<Uuid>,
    pub entry_code: Option<String>,
    /// Whether an accepted difference needs a second person before posting.
    pub needs_approval: bool,
    /// The entry it would post today, while it has not posted; null when tax codes are not
    /// approved or there is nothing to post.
    pub preview: Option<Vec<PreviewLineDto>>,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: Uuid,
    pub updated_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<Uuid>,
    pub submitted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub approved_by: Option<Uuid>,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    /// The approver's comment, or why it was sent back.
    pub decision_comment: Option<String>,
    pub posted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub posted_at: Option<OffsetDateTime>,
    pub cancelled_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    /// Send back as `expected_version`.
    pub version: i32,
    pub lines: Vec<BillLineDto>,
}

impl BillDto {
    pub fn new(b: Bill, preview: Option<Vec<PreviewLine>>) -> Self {
        let lines: Vec<BillLineDto> = b.lines.iter().map(bill_line).collect();
        let needs_approval = b.lines.iter().any(|l| {
            MatchLine {
                ordered: l.facts.ordered,
                received: l.facts.received,
                order_price: l.facts.order_price,
                receipt_price: l.facts.receipt_price,
                quantity: l.quantity,
                unit_price: l.unit_price,
                tax_code: l.tax_code.clone(),
                decision: l.decision,
            }
            .needs_approval()
        });
        Self {
            id: b.id.as_uuid(),
            code: b.code,
            supplier_id: b.supplier_id.as_uuid(),
            supplier_code: b.supplier_code,
            supplier_name: b.supplier_name,
            branch_id: b.branch_id.as_uuid(),
            branch_name: b.branch_name,
            supplier_invoice: b.header.supplier_invoice,
            bill_date: b.header.bill_date.to_string(),
            due_date: b.header.due_date.to_string(),
            notes: b.header.notes,
            status: b.status.into(),
            match_status: b.match_status.into(),
            exception_count: b.exception_count,
            goods_total: b.goods_total.to_string(),
            tax_total: b.tax_total.to_string(),
            total: b.total.to_string(),
            balance_due: b.balance_due.map(|m| m.to_string()),
            entry_id: b.entry_id.map(|e| e.as_uuid()),
            entry_code: b.entry_code,
            needs_approval,
            preview: preview.map(|p| p.into_iter().map(Into::into).collect()),
            created_by: b.created_by.as_uuid(),
            created_by_name: b.created_by_name,
            created_at: b.created_at,
            updated_by: b.updated_by.as_uuid(),
            updated_by_name: b.updated_by_name,
            updated_at: b.updated_at,
            submitted_by: b.submitted_by.map(|u| u.as_uuid()),
            submitted_by_name: b.submitted_by_name,
            submitted_at: b.submitted_at,
            approved_by: b.approved_by.map(|u| u.as_uuid()),
            approved_by_name: b.approved_by_name,
            approved_at: b.approved_at,
            decision_comment: b.decision_comment,
            posted_by_name: b.posted_by_name,
            posted_at: b.posted_at,
            cancelled_by_name: b.cancelled_by_name,
            cancelled_at: b.cancelled_at,
            cancel_reason: b.cancel_reason,
            version: b.version,
            lines,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BillSummaryDto {
    pub id: Uuid,
    pub code: Option<String>,
    pub supplier_id: Uuid,
    pub supplier_name: String,
    pub supplier_invoice: String,
    pub branch_name: String,
    pub receipt_numbers: Vec<i64>,
    pub order_numbers: Vec<i64>,
    #[schema(example = "2026-12-08")]
    pub bill_date: String,
    #[schema(example = "2026-12-08")]
    pub due_date: String,
    pub total: String,
    pub balance_due: Option<String>,
    pub status: BillStatusDto,
    pub match_status: BillMatchDto,
    pub exception_count: i16,
}

impl From<BillSummary> for BillSummaryDto {
    fn from(b: BillSummary) -> Self {
        Self {
            id: b.id.as_uuid(),
            code: b.code,
            supplier_id: b.supplier_id.as_uuid(),
            supplier_name: b.supplier_name,
            supplier_invoice: b.supplier_invoice,
            branch_name: b.branch_name,
            receipt_numbers: b.receipt_numbers,
            order_numbers: b.order_numbers,
            bill_date: b.bill_date.to_string(),
            due_date: b.due_date.to_string(),
            total: b.total.to_string(),
            balance_due: b.balance_due.map(|m| m.to_string()),
            status: b.status.into(),
            match_status: b.match_status.into(),
            exception_count: b.exception_count,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BillPage {
    pub items: Vec<BillSummaryDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BillQuery {
    pub supplier_id: Option<Uuid>,
    pub status: Option<BillStatusDto>,
    /// Posted bills with something owed, due on or before this day (`YYYY-MM-DD`).
    pub due_by: Option<String>,
    /// Only bills with a line undecided, held or disputed.
    pub exceptions: Option<bool>,
    /// Part of the supplier's invoice number, the BILL number or the supplier's name.
    pub q: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateBillRequest {
    pub supplier_id: Uuid,
    /// 1-50 posted receipts of the supplier, all at one site; every line not yet billed is
    /// prefilled with what was received at the received price.
    pub receipt_ids: Vec<Uuid>,
    /// The tax code every line starts with (an approved VAT code).
    #[schema(example = "S16")]
    pub tax_code: String,
    #[schema(example = "GSK-INV-77812")]
    pub supplier_invoice: String,
    #[schema(example = "2026-12-08")]
    pub bill_date: String,
    /// Left out: the bill date plus the supplier's payment terms.
    pub due_date: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BillLineEdit {
    pub line_no: i16,
    pub quantity: i64,
    /// VAT-exclusive per unit, up to 4 places.
    #[schema(example = "262.50")]
    pub unit_price: String,
    pub tax_code: String,
    /// For a line that differs from its receipt; cleared when it no longer differs.
    pub decision: Option<LineDecisionDto>,
    /// Required to hold or dispute.
    pub decision_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateBillRequest {
    /// The `version` you last read.
    pub expected_version: i32,
    pub supplier_invoice: Option<String>,
    pub bill_date: Option<String>,
    pub due_date: Option<String>,
    pub notes: Option<String>,
    /// Lines to change; others keep their figures.
    #[serde(default)]
    pub lines: Vec<BillLineEdit>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BillStepRequest {
    /// The `version` you last read.
    pub expected_version: i32,
    /// Approving: optional. Sending back (`reject`) or cancelling: required, the reason.
    pub comment: Option<String>,
}

/// A step on a bill.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BillStepDto {
    Submit,
    Approve,
    Reject,
    Post,
    Cancel,
}
