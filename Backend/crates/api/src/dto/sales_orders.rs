//! Sales order shapes (plan `sales-orders`, phase 2). Amounts are exact decimal strings in KES,
//! excluding VAT; quantities are whole sale units unless named `base`.

use medina_application::ports::names::Names;
use medina_application::ports::pricing::PriceSource;
use medina_application::ports::sales_orders::{
    BackorderRow, OrderException, OrderLine, SalesOrderSummary,
};
use medina_application::ports::store::Branch;
use medina_application::sales_orders::{
    Assessment, CreditAssessment, DraftInput, DraftLineInput, LineAssessment, OrderView,
};
use medina_domain::sales::customers::{CustomerStatus, LicenceStatus};
use medina_domain::sales::orders::{
    ExceptionDecision, ExceptionKind, ExceptionStatus, Fulfilment, OrderChannel, OrderStatus,
    ShortAction, order_code,
};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, CustomerId, SkuId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

fn money(d: Decimal) -> String {
    format!("{d:.2}")
}

/// Mirrors a domain enum as an API enum (same snake_case words).
macro_rules! mirror {
    ($(#[$meta:meta])* $dto:ident <=> $domain:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $dto { $($variant),+ }

        impl From<$domain> for $dto {
            fn from(v: $domain) -> Self {
                match v { $($domain::$variant => Self::$variant),+ }
            }
        }

        impl From<$dto> for $domain {
            fn from(v: $dto) -> Self {
                match v { $($dto::$variant => Self::$variant),+ }
            }
        }
    };
}

mirror!(
    /// Draft → awaiting approval → confirmed → picking → packed → dispatched → delivered (or
    /// partly delivered); or cancelled. After confirmation it follows the lines.
    OrderStatusDto <=> OrderStatus {
        Draft, AwaitingApproval, Confirmed, Picking, Packed, Dispatched, PartlyDelivered,
        Delivered, Cancelled
    }
);
mirror!(
    /// How the order came in (recorded by hand).
    OrderChannelDto <=> OrderChannel { Phone, Whatsapp, Email, WalkIn, Other }
);
mirror!(
    /// Delivered to the customer, or collected at the selling site.
    FulfilmentDto <=> Fulfilment { Delivery, Collect }
);
mirror!(
    /// What happens to the part of a line not in stock at confirmation.
    ShortActionDto <=> ShortAction { Backorder, Cancel }
);
mirror!(
    /// Why an order waits for a second person.
    ExceptionKindDto <=> ExceptionKind { Price, Credit, Licence }
);
mirror!(
    ExceptionStatusDto <=> ExceptionStatus { Pending, Approved, Rejected, Void }
);
mirror!(
    ExceptionDecisionDto <=> ExceptionDecision { Approve, Reject }
);

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DraftLineRequest {
    pub sku_id: Uuid,
    /// One of the SKU's sale units (`BOX`, `STRIP` …).
    #[schema(example = "BOX")]
    pub unit_code: String,
    /// Whole units, 1-1000000.
    pub quantity: i64,
    /// Default `backorder`.
    pub if_short: Option<ShortActionDto>,
    /// A price typed by hand (needs approval by `pricing.override`); with a reason.
    #[schema(example = "320.00")]
    pub override_price: Option<String>,
    pub override_reason: Option<String>,
}

/// A whole draft order. On replace, `expected_version` is required and the customer never
/// changes.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DraftOrderRequest {
    pub customer_id: Uuid,
    /// The selling site (an active branch or the main warehouse).
    pub site_id: Uuid,
    pub channel: OrderChannelDto,
    /// The caller's phone, the email subject, the WhatsApp message …
    pub source_reference: Option<String>,
    pub fulfilment: FulfilmentDto,
    /// The label of one of the customer's addresses; default its default address.
    pub delivery_label: Option<String>,
    /// YYYY-MM-DD.
    pub requested_delivery_on: Option<String>,
    pub note: Option<String>,
    /// Up to 200; may be empty while drafting.
    #[serde(default)]
    pub lines: Vec<DraftLineRequest>,
    /// Required on replace.
    pub expected_version: Option<i32>,
}

impl DraftOrderRequest {
    /// `None` when `requested_delivery_on` is not a date.
    pub fn input(&self) -> Option<DraftInput> {
        let r = self;
        let requested_delivery_on = match r
            .requested_delivery_on
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
        {
            None => None,
            Some(raw) => Some(medina_application::credit::parse_date(raw)?),
        };
        Some(DraftInput {
            customer: CustomerId::from_uuid(r.customer_id),
            site: BranchId::from_uuid(r.site_id),
            channel: r.channel.into(),
            source_reference: r.source_reference.clone(),
            fulfilment: r.fulfilment.into(),
            delivery_label: r.delivery_label.clone(),
            requested_delivery_on,
            note: r.note.clone(),
            lines: r
                .lines
                .iter()
                .map(|l| DraftLineInput {
                    sku: SkuId::from_uuid(l.sku_id),
                    unit_code: l.unit_code.clone(),
                    quantity: l.quantity,
                    if_short: l.if_short.map(Into::into),
                    override_price: l.override_price.clone(),
                    override_reason: l.override_reason.clone(),
                })
                .collect(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ConfirmRequest {
    pub expected_version: i32,
    /// Asks for a credit exception when the order goes over the limit.
    pub credit_reason: Option<String>,
    /// Asks a head of branch to let the order go ahead with an expired PPB licence.
    pub licence_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DecisionRequest {
    pub expected_version: i32,
    pub decision: ExceptionDecisionDto,
    /// Required to reject, and to approve a credit or licence exception.
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CancelRequest {
    pub expected_version: i32,
    pub reason: String,
    /// Cancel only what is left of this line; leave out to cancel the order.
    pub line_no: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VersionRequest {
    pub expected_version: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AllocateRequest {
    pub expected_version: i32,
    /// Units to reserve; default all backordered. What is free in whole units is reserved.
    pub quantity: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DeliveryDto {
    pub label: String,
    pub address: String,
    pub town: Option<String>,
    pub route_id: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OrderLineDto {
    pub line_no: i32,
    pub sku_id: Uuid,
    #[schema(example = "SKU-000004")]
    pub stock_code: String,
    pub sku_label: String,
    pub unit_code: String,
    /// Base units in one unit.
    pub per_unit: i64,
    pub quantity: i64,
    pub if_short: ShortActionDto,
    pub override_price: Option<String>,
    pub override_reason: Option<String>,
    /// Frozen at confirmation.
    pub unit_price: Option<String>,
    /// `agreement`, `branch`, `organization` or `override`.
    pub price_source: Option<String>,
    pub list_price: Option<String>,
    pub below_minimum: Option<bool>,
    /// Frozen price × units not cancelled.
    pub line_total: Option<String>,
    pub reserved_quantity: i64,
    pub backordered_quantity: i64,
    pub cancelled_quantity: i64,
    /// Taken off the shelf (slice 3): staged + packed + in transit + delivered.
    pub picked_quantity: i64,
    /// Picked, waiting for the packing check.
    pub staged_quantity: i64,
    /// Checked and ready for a delivery run (or the counter).
    pub packed_quantity: i64,
    /// On a dispatched delivery run.
    pub in_transit_quantity: i64,
    pub delivered_quantity: i64,
    pub cancel_reason: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub backordered_at: Option<OffsetDateTime>,
    /// The batches the line holds now, earliest expiry first, in base units.
    pub batches: Vec<ReservedBatchDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReservedBatchDto {
    pub lot_number: String,
    /// YYYY-MM-DD.
    pub expires_on: String,
    pub base_quantity: i64,
}

impl OrderLineDto {
    fn named(l: &OrderLine, names: &Names) -> Self {
        let (stock_code, sku_label) = names.sku(l.sku_id);
        Self {
            line_no: l.line_no,
            sku_id: l.sku_id.as_uuid(),
            stock_code,
            sku_label,
            unit_code: l.unit_code.clone(),
            per_unit: l.per_unit,
            quantity: l.quantity,
            if_short: l.if_short.into(),
            override_price: l.override_price.map(money),
            override_reason: l.override_reason.clone(),
            unit_price: l.unit_price.map(money),
            price_source: l.price_source.clone(),
            list_price: l.list_price.map(money),
            below_minimum: l.below_minimum,
            line_total: l.unit_price.map(|p| {
                money(medina_domain::sales::orders::line_total(
                    p,
                    l.quantity - l.cancelled_quantity,
                ))
            }),
            reserved_quantity: l.reserved_quantity,
            backordered_quantity: l.backordered_quantity,
            cancelled_quantity: l.cancelled_quantity,
            picked_quantity: l.picked_quantity,
            staged_quantity: l.staged_quantity,
            packed_quantity: l.packed_quantity,
            in_transit_quantity: l.in_transit_quantity,
            delivered_quantity: l.delivered_quantity,
            cancel_reason: l.cancel_reason.clone(),
            backordered_at: l.backordered_at,
            batches: l
                .batches
                .iter()
                .map(|b| ReservedBatchDto {
                    lot_number: b.lot_number.clone(),
                    expires_on: b.expires_on.to_string(),
                    base_quantity: b.base_quantity,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OrderExceptionDto {
    pub id: Uuid,
    pub number: i32,
    pub kind: ExceptionKindDto,
    pub line_no: Option<i32>,
    pub reason: String,
    /// The figures at the time (prices; limit, balance, open orders, used after, over by;
    /// licence expiry), as exact decimal strings.
    #[schema(value_type = Object)]
    pub detail: serde_json::Value,
    pub status: ExceptionStatusDto,
    pub requested_by: Uuid,
    pub requested_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub comment: Option<String>,
    /// The caller may decide it now.
    pub can_decide: bool,
}

impl OrderExceptionDto {
    fn named(e: &OrderException, names: &Names, can_decide: bool) -> Self {
        Self {
            id: e.id.as_uuid(),
            number: e.number,
            kind: e.kind.into(),
            line_no: e.line_no,
            reason: e.reason.clone(),
            detail: e.detail.clone(),
            status: e.status.into(),
            requested_by: e.requested_by.as_uuid(),
            requested_by_name: names.user(e.requested_by),
            requested_at: e.requested_at,
            decided_by: e.decided_by.map(|u| u.as_uuid()),
            decided_by_name: names.user_opt(e.decided_by),
            decided_at: e.decided_at,
            comment: e.comment.clone(),
            can_decide,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LinePreviewDto {
    pub line_no: i32,
    /// The price in force at the customer's level or agreement; null: no price (BD-55).
    pub list_price: Option<String>,
    /// `agreement`, `branch` or `organization`.
    pub source: Option<String>,
    /// What the line would sell at (the override, else the price in force).
    pub unit_price: Option<String>,
    pub below_minimum: Option<bool>,
    /// The site's minimum for the unit: cost readers only (BD-43).
    pub minimum_price: Option<String>,
    /// Whole units free to reserve at the site now (lines of one SKU share them in order).
    pub available_units: i64,
    pub would_reserve: i64,
    pub would_short: i64,
    pub line_total: Option<String>,
    /// The customer is a retail outlet and this product is not flagged general sale (BD-58).
    pub not_general_sale: bool,
}

impl From<&LineAssessment> for LinePreviewDto {
    fn from(l: &LineAssessment) -> Self {
        Self {
            line_no: l.line_no,
            list_price: l.list_price.map(money),
            source: l.source.map(|s| {
                match s {
                    PriceSource::Agreement => "agreement",
                    PriceSource::Branch => "branch",
                    PriceSource::Organization => "organization",
                }
                .to_owned()
            }),
            unit_price: l.unit_price.map(money),
            below_minimum: l.below_minimum,
            minimum_price: l.minimum_price.map(money),
            available_units: l.available_units,
            would_reserve: l.would_reserve,
            would_short: l.would_short,
            line_total: l.line_total.map(money),
            not_general_sale: l.not_general_sale,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditPreviewDto {
    pub limit: String,
    pub balance: Option<String>,
    /// The customer's other open orders not yet invoiced, with VAT.
    pub open_orders: String,
    /// This order's value with VAT (VAT from the approved tax settings; none until approved).
    pub this_order: String,
    pub used_after: String,
    /// Negative when over.
    pub available_after: String,
    pub over_limit: bool,
}

impl From<&CreditAssessment> for CreditPreviewDto {
    fn from(c: &CreditAssessment) -> Self {
        Self {
            limit: money(c.limit),
            balance: c.balance.map(money),
            open_orders: money(c.open_orders),
            this_order: money(c.this_order),
            used_after: money(c.used_after),
            available_after: money(c.available_after),
            over_limit: c.over_limit,
        }
    }
}

/// What confirming now would do (design O3).
#[derive(Debug, Serialize, ToSchema)]
pub struct OrderPreviewDto {
    /// Today at the selling site (prices are read for it).
    /// YYYY-MM-DD.
    pub today: String,
    pub lines: Vec<LinePreviewDto>,
    pub total: String,
    /// Null: a cash customer, no credit test.
    pub credit: Option<CreditPreviewDto>,
    /// `active`, `on_hold`, `blocked`.
    pub customer_status: String,
    /// `ok`, `expiring`, `expired`, `none`.
    pub licence_status: String,
    /// Exceptions confirming would raise (approval needed).
    pub exceptions: Vec<ExceptionKindDto>,
    /// What stops confirmation: `NO_PRICE`, `NOT_GENERAL_SALE`, `CUSTOMER_ON_HOLD`,
    /// `CUSTOMER_BLOCKED`.
    pub blockers: Vec<String>,
}

fn customer_status(s: CustomerStatus) -> String {
    s.as_str().to_owned()
}

fn licence(s: LicenceStatus) -> String {
    match s {
        LicenceStatus::Ok => "ok",
        LicenceStatus::Expiring => "expiring",
        LicenceStatus::Expired => "expired",
        LicenceStatus::None => "none",
    }
    .to_owned()
}

impl From<&Assessment> for OrderPreviewDto {
    fn from(a: &Assessment) -> Self {
        Self {
            today: a.today.to_string(),
            lines: a.lines.iter().map(Into::into).collect(),
            total: money(a.total),
            credit: a.credit.as_ref().map(Into::into),
            customer_status: customer_status(a.customer_status),
            licence_status: licence(a.licence_status),
            exceptions: a.exceptions.iter().map(|k| (*k).into()).collect(),
            blockers: a.blockers.iter().map(|b| (*b).to_owned()).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SiteDto {
    pub id: Uuid,
    pub code: String,
    pub name: String,
}

impl From<&Branch> for SiteDto {
    fn from(b: &Branch) -> Self {
        Self {
            id: b.id.as_uuid(),
            code: b.code.clone(),
            name: b.name.clone(),
        }
    }
}

/// A sales order. A draft prints or shares as a quotation at today's prices (`preview`);
/// prices are frozen when it is confirmed.
#[derive(Debug, Serialize, ToSchema)]
pub struct SalesOrderDto {
    pub id: Uuid,
    #[schema(example = "SO-00001")]
    pub reference: String,
    pub number: i32,
    pub status: OrderStatusDto,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub site: SiteDto,
    pub channel: OrderChannelDto,
    pub source_reference: Option<String>,
    pub fulfilment: FulfilmentDto,
    pub delivery: Option<DeliveryDto>,
    pub requested_delivery_on: Option<String>,
    pub note: Option<String>,
    /// Frozen prices × units not cancelled; for a draft, at today's prices.
    pub total: String,
    pub price_level: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub hold_expires_at: Option<OffsetDateTime>,
    /// Awaiting approval and the hold ran out: confirm it again.
    pub hold_expired: bool,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub confirmed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub confirmed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    pub cancelled_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    pub lines: Vec<OrderLineDto>,
    pub exceptions: Vec<OrderExceptionDto>,
    /// What confirming would do now (a draft, or an order whose hold ran out), for those who
    /// write or confirm orders at the site.
    pub preview: Option<OrderPreviewDto>,
}

impl SalesOrderDto {
    pub fn named(v: OrderView, names: &Names) -> Self {
        let o = &v.order;
        Self {
            id: o.id.as_uuid(),
            reference: order_code(o.number),
            number: o.number,
            status: o.status.into(),
            customer_id: o.customer_id.as_uuid(),
            customer_code: v.customer_code.clone(),
            customer_name: v.customer_name.clone(),
            site: (&v.site).into(),
            channel: o.channel.into(),
            source_reference: o.source_reference.clone(),
            fulfilment: o.fulfilment.into(),
            delivery: o.delivery.as_ref().map(|d| DeliveryDto {
                label: d.label.clone(),
                address: d.address.clone(),
                town: d.town.clone(),
                route_id: d.route_id.map(|r| r.as_uuid()),
            }),
            requested_delivery_on: o.requested_delivery_on.map(|d| d.to_string()),
            note: o.note.clone(),
            total: money(v.total),
            price_level: o.price_level.map(|l| l.as_str().to_owned()),
            hold_expires_at: o.hold_expires_at,
            hold_expired: v.hold_expired,
            created_by: o.created_by.as_uuid(),
            created_by_name: names.user(o.created_by),
            created_at: o.created_at,
            updated_by_name: names.user(o.updated_by),
            updated_at: o.updated_at,
            confirmed_by_name: names.user_opt(o.confirmed_by),
            confirmed_at: o.confirmed_at,
            approved_at: o.approved_at,
            cancelled_by_name: names.user_opt(o.cancelled_by),
            cancelled_at: o.cancelled_at,
            cancel_reason: o.cancel_reason.clone(),
            version: o.version,
            lines: o
                .lines
                .iter()
                .map(|l| OrderLineDto::named(l, names))
                .collect(),
            exceptions: o
                .exceptions
                .iter()
                .map(|e| OrderExceptionDto::named(e, names, v.decidable.contains(&e.id)))
                .collect(),
            preview: v.preview.as_ref().map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SalesOrderSummaryDto {
    pub id: Uuid,
    pub reference: String,
    pub number: i32,
    pub status: OrderStatusDto,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub site_id: Uuid,
    pub site_name: String,
    pub channel: OrderChannelDto,
    pub source_reference: Option<String>,
    pub line_count: i64,
    /// Null for a draft.
    pub total: Option<String>,
    pub backordered_lines: i64,
    pub pending_exceptions: i64,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub requested_delivery_on: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub hold_expires_at: Option<OffsetDateTime>,
}

impl SalesOrderSummaryDto {
    pub fn named(s: SalesOrderSummary, branches: &[Branch], names: &Names) -> Self {
        Self {
            id: s.id.as_uuid(),
            reference: order_code(s.number),
            number: s.number,
            status: s.status.into(),
            customer_id: s.customer_id.as_uuid(),
            customer_code: s.customer_code,
            customer_name: s.customer_name,
            site_id: s.site_id.as_uuid(),
            site_name: branches
                .iter()
                .find(|b| b.id == s.site_id)
                .map(|b| b.name.clone())
                .unwrap_or_default(),
            channel: s.channel.into(),
            source_reference: s.source_reference,
            line_count: s.line_count,
            total: s.total.map(money),
            backordered_lines: s.backordered_lines,
            pending_exceptions: s.pending_exceptions,
            created_by_name: names.user(s.created_by),
            created_at: s.created_at,
            requested_delivery_on: s.requested_delivery_on.map(|d| d.to_string()),
            hold_expires_at: s.hold_expires_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SalesOrderPage {
    pub items: Vec<SalesOrderSummaryDto>,
    /// Pass as `before` for the next page; null on the last.
    pub next_before: Option<i32>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SalesOrderQuery {
    pub status: Option<OrderStatusDto>,
    pub channel: Option<OrderChannelDto>,
    pub site_id: Option<Uuid>,
    pub customer_id: Option<Uuid>,
    /// `true`: only orders the caller wrote.
    pub mine: Option<bool>,
    /// Created on or after (YYYY-MM-DD, UTC).
    pub from: Option<String>,
    /// Created on or before (YYYY-MM-DD, UTC).
    pub to: Option<String>,
    /// `true`: only orders with backordered lines.
    pub backordered: Option<bool>,
    pub before: Option<i32>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BackorderQuery {
    pub site_id: Option<Uuid>,
    pub sku_id: Option<Uuid>,
    /// 1-500, default 200.
    pub limit: Option<u32>,
}

/// One backordered line, oldest first (allocate the oldest first, BD-57).
#[derive(Debug, Serialize, ToSchema)]
pub struct BackorderDto {
    pub order_id: Uuid,
    pub order_reference: String,
    pub order_version: i32,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub site_id: Uuid,
    pub line_no: i32,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub unit_code: String,
    pub backordered_quantity: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub backordered_at: OffsetDateTime,
    /// Whole units free to reserve at the site now.
    pub available_units: i64,
}

impl BackorderDto {
    pub fn named(r: BackorderRow, names: &Names) -> Self {
        let (stock_code, sku_label) = names.sku(r.sku_id);
        Self {
            order_id: r.order_id.as_uuid(),
            order_reference: order_code(r.order_number),
            order_version: r.order_version,
            customer_id: r.customer_id.as_uuid(),
            customer_code: r.customer_code,
            customer_name: r.customer_name,
            site_id: r.site_id.as_uuid(),
            line_no: r.line_no,
            sku_id: r.sku_id.as_uuid(),
            stock_code,
            sku_label,
            unit_code: r.unit_code,
            backordered_quantity: r.backordered_quantity,
            backordered_at: r.backordered_at,
            available_units: if r.per_unit > 0 {
                r.available_to_promise / r.per_unit
            } else {
                0
            },
        }
    }
}
