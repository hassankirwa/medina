//! Purchase order shapes (increment 7.2, ADR 0013).

use medina_application::ports::names::Names;
use medina_application::ports::procurement::{PurchaseOrder, PurchaseOrderLine};
use medina_application::purchase_orders::{LineInput, OrderEdit, OrderInput, StepInput};
use medina_domain::procurement::order::{IssueMethod, OrderAction, PurchaseOrderStatus};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, SkuId, SupplierId};
use serde::{Deserialize, Deserializer, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// `null` clears the field; leaving it out keeps it.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PurchaseOrderStatusDto {
    Draft,
    Submitted,
    Approved,
    Issued,
    PartiallyReceived,
    Received,
    Cancelled,
    Closed,
}

impl From<PurchaseOrderStatus> for PurchaseOrderStatusDto {
    fn from(s: PurchaseOrderStatus) -> Self {
        use PurchaseOrderStatus as S;
        match s {
            S::Draft => Self::Draft,
            S::Submitted => Self::Submitted,
            S::Approved => Self::Approved,
            S::Issued => Self::Issued,
            S::PartiallyReceived => Self::PartiallyReceived,
            S::Received => Self::Received,
            S::Cancelled => Self::Cancelled,
            S::Closed => Self::Closed,
        }
    }
}

impl From<PurchaseOrderStatusDto> for PurchaseOrderStatus {
    fn from(s: PurchaseOrderStatusDto) -> Self {
        use PurchaseOrderStatusDto as D;
        match s {
            D::Draft => Self::Draft,
            D::Submitted => Self::Submitted,
            D::Approved => Self::Approved,
            D::Issued => Self::Issued,
            D::PartiallyReceived => Self::PartiallyReceived,
            D::Received => Self::Received,
            D::Cancelled => Self::Cancelled,
            D::Closed => Self::Closed,
        }
    }
}

/// How the order reached the supplier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueMethodDto {
    Email,
    Phone,
    InPerson,
    Portal,
    Other,
}

impl From<IssueMethod> for IssueMethodDto {
    fn from(m: IssueMethod) -> Self {
        match m {
            IssueMethod::Email => Self::Email,
            IssueMethod::Phone => Self::Phone,
            IssueMethod::InPerson => Self::InPerson,
            IssueMethod::Portal => Self::Portal,
            IssueMethod::Other => Self::Other,
        }
    }
}

impl IssueMethodDto {
    fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Phone => "phone",
            Self::InPerson => "in_person",
            Self::Portal => "portal",
            Self::Other => "other",
        }
    }
}

/// A step on an order.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OrderStepPath {
    /// Procurement sends a draft for approval (`procurement.po.draft`).
    Submit,
    /// The approver approves (`procurement.po.approve`); never someone who drafted, edited
    /// or submitted the order.
    Approve,
    /// The approver sends it back to draft with a `reason` (`procurement.po.approve`).
    Return,
    /// Procurement records that the approved order was sent, with `method`
    /// (`procurement.po.draft`).
    Issue,
    /// Procurement cancels an order nothing was received against, with a `reason`.
    Cancel,
    /// Procurement closes the rest of a partly received order, with a `reason`.
    Close,
}

impl From<OrderStepPath> for OrderAction {
    fn from(s: OrderStepPath) -> Self {
        match s {
            OrderStepPath::Submit => Self::Submit,
            OrderStepPath::Approve => Self::Approve,
            OrderStepPath::Return => Self::Return,
            OrderStepPath::Issue => Self::Issue,
            OrderStepPath::Cancel => Self::Cancel,
            OrderStepPath::Close => Self::Close,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OrderLineRequest {
    /// An approved SKU the supplier sells in `unit_code` (an active supplier item).
    pub sku_id: Uuid,
    /// An approved purchase unit of the SKU.
    #[schema(example = "box")]
    pub unit_code: String,
    /// Whole units, in the unit's ordering multiple.
    #[schema(example = 10)]
    pub quantity: u64,
    /// Agreed KES per unit, whole cents; a reference for the invoice, not a valuation.
    #[schema(example = "1250.50")]
    pub unit_price: Option<String>,
}

impl From<&OrderLineRequest> for LineInput {
    fn from(l: &OrderLineRequest) -> Self {
        Self {
            sku_id: SkuId::from_uuid(l.sku_id),
            unit_code: l.unit_code.clone(),
            quantity: l.quantity,
            unit_price: l.unit_price.clone(),
        }
    }
}

/// A new draft order.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PurchaseOrderRequest {
    /// Active and not blocked.
    pub supplier_id: Uuid,
    /// The receiving site: an active branch or the main warehouse.
    pub branch_id: Uuid,
    /// When the goods are expected, `YYYY-MM-DD`.
    #[schema(example = "2026-12-03")]
    pub expected_on: Option<String>,
    pub notes: Option<String>,
    /// 1-200 lines, one per SKU and unit.
    pub lines: Vec<OrderLineRequest>,
}

impl From<&PurchaseOrderRequest> for OrderInput {
    fn from(r: &PurchaseOrderRequest) -> Self {
        Self {
            supplier_id: SupplierId::from_uuid(r.supplier_id),
            branch_id: BranchId::from_uuid(r.branch_id),
            expected_on: r.expected_on.clone(),
            notes: r.notes.clone(),
            lines: r.lines.iter().map(Into::into).collect(),
        }
    }
}

/// Changes to a draft. Absent fields stay; `null` clears `expected_on` or `notes`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PurchaseOrderPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<String>, nullable)]
    pub expected_on: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<String>, nullable)]
    pub notes: Option<Option<String>>,
    /// Replaces every line.
    pub lines: Option<Vec<OrderLineRequest>>,
}

impl From<&PurchaseOrderPatch> for OrderEdit {
    fn from(p: &PurchaseOrderPatch) -> Self {
        Self {
            expected_on: p.expected_on.clone(),
            notes: p.notes.clone(),
            lines: p.lines.as_ref().map(|l| l.iter().map(Into::into).collect()),
        }
    }
}

/// What a step carries.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OrderStepRequest {
    /// Required to return, cancel or close; refused otherwise. 1-500 characters.
    #[schema(example = "Supplier cannot deliver before January")]
    pub reason: Option<String>,
    /// Required to issue: how the order was sent.
    pub method: Option<IssueMethodDto>,
    /// Optional with issue: an email subject, a call note or a portal number.
    #[schema(example = "Emailed to the orders desk")]
    pub reference: Option<String>,
}

impl From<&OrderStepRequest> for StepInput {
    fn from(r: &OrderStepRequest) -> Self {
        Self {
            reason: r.reason.clone(),
            method: r.method.map(|m| m.as_str().to_owned()),
            reference: r.reference.clone(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PurchaseOrderLineDto {
    pub line_no: i16,
    pub sku_id: Uuid,
    /// The SKU's stock code.
    #[schema(example = "SKU-000004")]
    pub stock_code: String,
    /// The SKU's catalogue label.
    pub sku_label: String,
    pub supplier_item_id: Uuid,
    /// The unit version the line was written with.
    pub sku_uom_id: Uuid,
    pub unit_code: String,
    pub conversion_version: i32,
    /// One unit is `numerator / denominator` base units.
    pub numerator: i32,
    pub denominator: i32,
    /// In `unit_code`.
    pub quantity: i64,
    /// In the SKU's base unit.
    pub base_quantity: i64,
    /// KES per unit.
    #[schema(example = "1250.50")]
    pub unit_price: Option<String>,
    /// `quantity` × `unit_price`, KES.
    #[schema(example = "12505.00")]
    pub line_total: Option<String>,
    pub received_quantity: i64,
    /// Still to come: `quantity` − `received_quantity`.
    pub outstanding_quantity: i64,
    /// Free goods received; not counted against `quantity`.
    pub bonus_quantity: i64,
}

impl PurchaseOrderLineDto {
    fn named(l: PurchaseOrderLine, names: &Names) -> Self {
        let (stock_code, sku_label) = names.sku(l.sku_id);
        Self {
            stock_code,
            sku_label,
            outstanding_quantity: l.outstanding(),
            line_total: l
                .unit_price
                .map(|p| format!("{:.2}", p * Decimal::from(l.quantity))),
            unit_price: l.unit_price.map(|p| format!("{p:.2}")),
            line_no: l.line_no,
            sku_id: l.sku_id.as_uuid(),
            supplier_item_id: l.supplier_item_id.as_uuid(),
            sku_uom_id: l.sku_uom_id.as_uuid(),
            unit_code: l.unit_code,
            conversion_version: l.conversion_version,
            numerator: l.numerator,
            denominator: l.denominator,
            quantity: l.quantity,
            base_quantity: l.base_quantity,
            received_quantity: l.received_quantity,
            bonus_quantity: l.bonus_quantity,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PurchaseOrderDto {
    pub id: Uuid,
    /// Per organization, from 1, without gaps.
    pub number: i64,
    pub supplier_id: Uuid,
    pub supplier_code: String,
    pub supplier_name: String,
    /// The receiving site.
    pub branch_id: Uuid,
    pub status: PurchaseOrderStatusDto,
    pub expected_on: Option<String>,
    pub notes: Option<String>,
    pub lines: Vec<PurchaseOrderLineDto>,
    /// Sum of the line totals, KES, when every line has a price.
    #[schema(example = "12505.00")]
    pub total: Option<String>,
    pub created_by: Uuid,
    /// Display names of the people in the `*_by` fields.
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
    /// Why the approver last sent it back to draft.
    pub return_comment: Option<String>,
    pub issue_method: Option<IssueMethodDto>,
    pub issue_reference: Option<String>,
    pub issued_by: Option<Uuid>,
    pub issued_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub issued_at: Option<OffsetDateTime>,
    /// Who cancelled or closed it, and why.
    pub ended_by: Option<Uuid>,
    pub ended_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub ended_at: Option<OffsetDateTime>,
    pub end_reason: Option<String>,
    /// Send back as `expected_version` when editing.
    pub version: i32,
}

impl PurchaseOrderDto {
    /// `names` from `medina_application::names::for_orders`.
    pub fn named(o: PurchaseOrder, names: &Names) -> Self {
        let total = o
            .lines
            .iter()
            .map(|l| l.unit_price.map(|p| p * Decimal::from(l.quantity)))
            .sum::<Option<Decimal>>()
            .filter(|_| !o.lines.is_empty())
            .map(|t| format!("{t:.2}"));
        let supplier = names.supplier(o.supplier_id);
        Self {
            id: o.id.as_uuid(),
            number: o.number,
            supplier_id: o.supplier_id.as_uuid(),
            supplier_code: supplier.code,
            supplier_name: supplier.name,
            branch_id: o.branch_id.as_uuid(),
            status: o.status.into(),
            expected_on: o.expected_on.map(|d| d.to_string()),
            notes: o.notes,
            lines: o
                .lines
                .into_iter()
                .map(|l| PurchaseOrderLineDto::named(l, names))
                .collect(),
            total,
            created_by: o.created_by.as_uuid(),
            created_by_name: names.user(o.created_by),
            created_at: o.created_at,
            updated_by: o.updated_by.as_uuid(),
            updated_by_name: names.user(o.updated_by),
            updated_at: o.updated_at,
            submitted_by: o.submitted_by.map(|u| u.as_uuid()),
            submitted_by_name: names.user_opt(o.submitted_by),
            submitted_at: o.submitted_at,
            approved_by: o.approved_by.map(|u| u.as_uuid()),
            approved_by_name: names.user_opt(o.approved_by),
            approved_at: o.approved_at,
            return_comment: o.return_comment,
            issue_method: o.issue_method.map(Into::into),
            issue_reference: o.issue_reference,
            issued_by: o.issued_by.map(|u| u.as_uuid()),
            issued_by_name: names.user_opt(o.issued_by),
            issued_at: o.issued_at,
            ended_by: o.ended_by.map(|u| u.as_uuid()),
            ended_by_name: names.user_opt(o.ended_by),
            ended_at: o.ended_at,
            end_reason: o.end_reason,
            version: o.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PurchaseOrderPage {
    /// Newest first.
    pub items: Vec<PurchaseOrderDto>,
    pub next_cursor: Option<Uuid>,
}
