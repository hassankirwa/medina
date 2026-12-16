//! Sales orders store (plan `sales-orders`, phase 2).
//!
//! Each command is one transaction: claim the idempotency key, lock the order, check its version
//! and status, write, audit, store the result. Confirmation and allocation reserve stock in the
//! same transaction through the reservation store's in-transaction functions (ADR 0015), under
//! the per-SKU stock lock; confirmation also takes a per-customer lock so two orders of one
//! customer are checked against the credit limit one after the other.

use medina_domain::pricing::PriceLevel;
use medina_domain::sales::calls::{CallDirection, CallOutcome, CallStatus};
use medina_domain::sales::orders::{
    ExceptionDecision, ExceptionKind, ExceptionStatus, Fulfilment, OrderChannel, OrderStatus,
    ShortAction,
};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CallId, CallbackId, CustomerId, DeliveryRouteId, OrderExceptionId, OrganizationId,
    SalesOrderAttachmentId, SalesOrderId, SkuId, SkuUomId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::CommandMeta;
use crate::error::AppResult;
use crate::ports::decimal_text;

/// The delivery address chosen for an order, copied from the customer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliverySnapshot {
    pub label: String,
    pub address: String,
    pub town: Option<String>,
    pub route_id: Option<DeliveryRouteId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderLine {
    pub line_no: i32,
    pub sku_id: SkuId,
    pub unit_code: String,
    /// Base units in one unit.
    pub per_unit: i64,
    /// Ordered, in the unit.
    pub quantity: i64,
    pub if_short: ShortAction,
    #[serde(default, with = "decimal_text::option")]
    pub override_price: Option<Decimal>,
    pub override_reason: Option<String>,
    /// Frozen at confirmation.
    #[serde(default, with = "decimal_text::option")]
    pub unit_price: Option<Decimal>,
    /// `agreement`, `branch`, `organization` or `override`.
    pub price_source: Option<String>,
    /// The price in force the override replaced (or the price itself).
    #[serde(default, with = "decimal_text::option")]
    pub list_price: Option<Decimal>,
    pub below_minimum: Option<bool>,
    pub reserved_quantity: i64,
    pub backordered_quantity: i64,
    pub cancelled_quantity: i64,
    /// Taken off the shelf (slice 3); its reservation was consumed. It is staged (picked, not
    /// yet checked), packed (checked, ready), in transit (on a dispatched run) or delivered.
    #[serde(default)]
    pub picked_quantity: i64,
    #[serde(default)]
    pub staged_quantity: i64,
    #[serde(default)]
    pub packed_quantity: i64,
    #[serde(default)]
    pub in_transit_quantity: i64,
    #[serde(default)]
    pub delivered_quantity: i64,
    pub cancel_reason: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub backordered_at: Option<OffsetDateTime>,
    /// The batches its active reservations hold, earliest expiry first (read only; O4).
    #[serde(default)]
    pub batches: Vec<ReservedBatch>,
}

/// Base units of one batch an order line holds now (active reservations, less what was issued).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReservedBatch {
    pub lot_number: String,
    pub expires_on: Date,
    pub base_quantity: i64,
}

impl OrderLine {
    /// Units still to supply: reserved or waiting for stock.
    pub fn open(&self) -> i64 {
        self.reserved_quantity + self.backordered_quantity
    }

    /// Units that can still be cancelled: not yet on the road or delivered (staged and packed
    /// stock goes back to the shelf).
    pub fn cancellable(&self) -> i64 {
        self.open() + self.staged_quantity + self.packed_quantity
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderException {
    pub id: OrderExceptionId,
    pub number: i32,
    pub kind: ExceptionKind,
    pub line_no: Option<i32>,
    pub reason: String,
    pub detail: serde_json::Value,
    pub status: ExceptionStatus,
    pub requested_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub decided_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SalesOrder {
    pub id: SalesOrderId,
    pub number: i32,
    pub customer_id: CustomerId,
    pub site_id: BranchId,
    pub channel: OrderChannel,
    pub source_reference: Option<String>,
    /// Who received the order (an email, a WhatsApp message).
    #[serde(default)]
    pub received_by: Option<UserId>,
    /// The person the sale is credited to (the maker when none was given).
    #[serde(default)]
    pub salesperson_id: Option<UserId>,
    #[serde(default)]
    pub customer_po: Option<String>,
    /// The email subject the order came with.
    #[serde(default)]
    pub source_subject: Option<String>,
    pub fulfilment: Fulfilment,
    pub delivery: Option<DeliverySnapshot>,
    pub requested_delivery_on: Option<Date>,
    pub note: Option<String>,
    pub status: OrderStatus,
    pub makers: Vec<UserId>,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub confirmed_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub confirmed_at: Option<OffsetDateTime>,
    pub customer_code: Option<String>,
    pub customer_name: Option<String>,
    pub price_level: Option<PriceLevel>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub hold_expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    pub cancelled_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    pub lines: Vec<OrderLine>,
    /// By number.
    pub exceptions: Vec<OrderException>,
}

impl SalesOrder {
    pub fn is_maker(&self, user: UserId) -> bool {
        self.makers.contains(&user)
    }

    /// The salesperson; orders written before it was recorded credit their maker.
    pub fn salesperson(&self) -> UserId {
        self.salesperson_id.unwrap_or(self.created_by)
    }

    /// Frozen prices × units not cancelled (zero for a draft).
    pub fn total(&self) -> Decimal {
        let mut total: Decimal = self.line_totals().map(|(_, t)| t).sum();
        total.rescale(2);
        total
    }

    /// Each priced line's SKU and its frozen price × units not cancelled, excluding VAT.
    pub fn line_totals(&self) -> impl Iterator<Item = (SkuId, Decimal)> + '_ {
        self.lines.iter().filter_map(|l| {
            l.unit_price.map(|p| {
                (
                    l.sku_id,
                    medina_domain::sales::orders::line_total(p, l.quantity - l.cancelled_quantity),
                )
            })
        })
    }
}

/// One row of the order list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesOrderSummary {
    pub id: SalesOrderId,
    pub number: i32,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub site_id: BranchId,
    pub channel: OrderChannel,
    pub source_reference: Option<String>,
    pub customer_po: Option<String>,
    pub salesperson_id: UserId,
    pub status: OrderStatus,
    pub line_count: i64,
    /// Frozen prices × units not cancelled; `None` for a draft.
    pub total: Option<Decimal>,
    pub backordered_lines: i64,
    pub pending_exceptions: i64,
    pub created_by: UserId,
    pub created_at: OffsetDateTime,
    pub requested_delivery_on: Option<Date>,
    pub hold_expires_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftLine {
    pub sku: SkuId,
    pub unit_code: String,
    /// The approved unit and its base units, as the SKU's sale units say.
    pub sku_uom_id: Option<SkuUomId>,
    pub per_unit: i64,
    pub quantity: i64,
    pub if_short: ShortAction,
    pub override_price: Option<Decimal>,
    pub override_reason: Option<String>,
}

/// A whole draft (create, or replace with its version).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftOrder {
    pub customer: CustomerId,
    pub site: BranchId,
    pub channel: OrderChannel,
    pub source_reference: Option<String>,
    pub received_by: Option<UserId>,
    pub salesperson: UserId,
    pub customer_po: Option<String>,
    pub source_subject: Option<String>,
    pub fulfilment: Fulfilment,
    pub delivery: Option<DeliverySnapshot>,
    pub requested_delivery_on: Option<Date>,
    pub note: Option<String>,
    pub lines: Vec<DraftLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderFilter {
    pub status: Option<OrderStatus>,
    pub channel: Option<OrderChannel>,
    pub site: Option<BranchId>,
    pub customer: Option<CustomerId>,
    /// Only orders this person wrote ("mine").
    pub created_by: Option<UserId>,
    /// Only orders credited to this salesperson.
    pub salesperson: Option<UserId>,
    /// The order's code (SO-00012 or 12), the customer's code or a part of its name, the
    /// customer PO or the source reference.
    pub text: Option<String>,
    /// Created on or after this day (UTC).
    pub from: Option<Date>,
    /// Created on or before this day (UTC).
    pub to: Option<Date>,
    /// Orders only with backordered lines.
    pub backordered: bool,
    /// Sites the caller reads (set by the use case; `None`: every site).
    pub visible: Option<Vec<BranchId>>,
    /// `next_before` of the previous page.
    pub before: Option<i32>,
    pub limit: u32,
}

/// One line's price as confirmation freezes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PricedLine {
    pub line_no: i32,
    pub unit_price: Decimal,
    pub source: String,
    pub list_price: Option<Decimal>,
    pub below_minimum: Option<bool>,
}

/// An exception the confirmation raises (the credit one is decided by the store, under the
/// customer lock).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewException {
    pub kind: ExceptionKind,
    pub line_no: Option<i32>,
    pub reason: String,
    pub detail: serde_json::Value,
}

/// The credit test the store runs under the customer lock (rule 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditCheck {
    pub limit: Decimal,
    /// The latest recorded balance (BD-48).
    pub balance: Option<Decimal>,
    /// The maker's reason for going over; without one an over-limit order is refused.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmPlan {
    pub expected_version: i32,
    pub customer_code: String,
    pub customer_name: String,
    pub price_level: PriceLevel,
    pub lines: Vec<PricedLine>,
    pub exceptions: Vec<NewException>,
    /// `None`: a cash customer, no credit test.
    pub credit: Option<CreditCheck>,
    /// The hold if it ends up awaiting approval (now + 4 hours).
    pub hold_until: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExceptionDecisionInput {
    pub expected_version: i32,
    pub exception: OrderExceptionId,
    pub decision: ExceptionDecision,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelInput {
    pub expected_version: i32,
    /// One line's remainder; `None`: the whole order.
    pub line_no: Option<i32>,
    pub reason: String,
}

/// One backordered line, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackorderRow {
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub order_version: i32,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub site_id: BranchId,
    pub line_no: i32,
    pub sku_id: SkuId,
    pub unit_code: String,
    pub per_unit: i64,
    pub backordered_quantity: i64,
    pub backordered_at: OffsetDateTime,
    /// Base units free to reserve at the site now.
    pub available_to_promise: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackorderFilter {
    pub site: Option<BranchId>,
    pub sku: Option<SkuId>,
    pub visible: Option<Vec<BranchId>>,
    pub limit: u32,
}

/// An order command that takes an `Idempotency-Key`, for replaying a retry before any check that
/// depends on the order's current state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderCommand {
    Confirm,
    Decide,
    Cancel,
    ExtendHold,
    Allocate,
    ChangeDelivery,
}

/// A new delivery for a confirmed order (fulfilment, address snapshot, requested date).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryChange {
    pub expected_version: i32,
    pub fulfilment: Fulfilment,
    pub delivery: Option<DeliverySnapshot>,
    pub requested_delivery_on: Option<Date>,
}

/// A file kept with an order (its bytes are read only to download it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderAttachment {
    pub id: SalesOrderAttachmentId,
    pub order_id: SalesOrderId,
    pub file_name: String,
    pub content_type: String,
    pub size_bytes: i32,
    pub uploaded_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub uploaded_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAttachment {
    pub file_name: String,
    pub content_type: &'static str,
    pub sha256: String,
    pub content: Vec<u8>,
}

/// A call that took or followed up an order (linked when the call was ended).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderCall {
    pub id: CallId,
    pub number: i32,
    pub direction: CallDirection,
    pub status: CallStatus,
    pub outcome: Option<CallOutcome>,
    pub phone: Option<String>,
    pub agent_id: UserId,
    pub started_at: OffsetDateTime,
    pub callback_id: Option<CallbackId>,
    /// Why the callback was promised, when the call answered one.
    pub callback_reason: Option<String>,
}

/// One entry of an order's audit trail, in the order it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderEvent {
    pub id: uuid::Uuid,
    pub seq: i64,
    pub action: String,
    pub actor_user_id: Option<UserId>,
    /// The person's display name, or the service's label.
    pub actor_name: Option<String>,
    pub reason: Option<String>,
    pub occurred_at: OffsetDateTime,
}

pub trait SalesOrderStore: Send + Sync {
    /// The order a completed command returned for this request's idempotency key, if any. The
    /// key must be the same actor's, for the same request (else a conflict); a key not used yet,
    /// or one whose command is still running, gives `None`.
    fn replayed(
        &self,
        meta: &CommandMeta,
        command: OrderCommand,
    ) -> impl Future<Output = AppResult<Option<SalesOrder>>> + Send;

    fn create_order(
        &self,
        meta: &CommandMeta,
        draft: &DraftOrder,
    ) -> impl Future<Output = AppResult<SalesOrder>> + Send;

    /// Replaces a draft whole, at its version.
    fn replace_draft(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
        draft: &DraftOrder,
    ) -> impl Future<Output = AppResult<SalesOrder>> + Send;

    /// Freezes prices, runs the credit test, reserves and confirms or sends for approval.
    fn confirm_order(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        plan: &ConfirmPlan,
    ) -> impl Future<Output = AppResult<SalesOrder>> + Send;

    /// Approves or rejects one pending exception. The last approval confirms the order (its
    /// stock then held until picked or cancelled); a rejection returns it to draft, releasing
    /// its stock.
    fn decide_exception(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        input: &ExceptionDecisionInput,
    ) -> impl Future<Output = AppResult<SalesOrder>> + Send;

    fn cancel_order(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        input: &CancelInput,
    ) -> impl Future<Output = AppResult<SalesOrder>> + Send;

    /// Moves the hold of an order awaiting approval to `until`.
    fn extend_hold(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
        until: OffsetDateTime,
    ) -> impl Future<Output = AppResult<SalesOrder>> + Send;

    /// Reserves up to `quantity` backordered units of a confirmed line (whole units, what is
    /// free); the rest stays backordered.
    fn allocate_backorder(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
        line_no: i32,
        quantity: Option<i64>,
    ) -> impl Future<Output = AppResult<SalesOrder>> + Send;

    fn get_order(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
    ) -> impl Future<Output = AppResult<Option<SalesOrder>>> + Send;

    /// Newest first.
    fn list_orders(
        &self,
        organization: OrganizationId,
        filter: &OrderFilter,
    ) -> impl Future<Output = AppResult<Vec<SalesOrderSummary>>> + Send;

    fn list_backorders(
        &self,
        organization: OrganizationId,
        filter: &BackorderFilter,
    ) -> impl Future<Output = AppResult<Vec<BackorderRow>>> + Send;

    /// Changes a confirmed order's delivery at its version; refused once it waits on a
    /// delivery run (the database holds the rule too).
    fn change_delivery(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        change: &DeliveryChange,
    ) -> impl Future<Output = AppResult<SalesOrder>> + Send;

    /// Whether the order waits on a delivery run (a pending stop of a planned or dispatched run).
    fn on_delivery_run(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
    ) -> impl Future<Output = AppResult<bool>> + Send;

    /// Keeps a file with the order (at most [`medina_domain::sales::orders::MAX_ATTACHMENTS`],
    /// counted under the order's lock; the same file twice is `DUPLICATE_ATTACHMENT`). Audited
    /// on the order.
    fn add_attachment(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        file: &NewAttachment,
    ) -> impl Future<Output = AppResult<OrderAttachment>> + Send;

    /// The order's files, oldest first.
    fn list_attachments(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
    ) -> impl Future<Output = AppResult<Vec<OrderAttachment>>> + Send;

    fn attachment_content(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
        attachment: SalesOrderAttachmentId,
    ) -> impl Future<Output = AppResult<Option<(OrderAttachment, Vec<u8>)>>> + Send;

    /// The calls linked to the order, oldest first.
    fn order_calls(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
    ) -> impl Future<Output = AppResult<Vec<OrderCall>>> + Send;

    /// The order's audit events by `audit_events.seq` (write order), at most `limit`.
    fn order_events(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<OrderEvent>>> + Send;

    /// Whether `user` is an active member of the organization.
    fn is_member(
        &self,
        organization: OrganizationId,
        user: UserId,
    ) -> impl Future<Output = AppResult<bool>> + Send;

    /// Whether `user` is an active member holding `sales.order.create` at `site`.
    fn may_sell_at(
        &self,
        organization: OrganizationId,
        user: UserId,
        site: BranchId,
    ) -> impl Future<Output = AppResult<bool>> + Send;

    /// Of `skus`, those whose product is flagged general sale (BD-58).
    fn general_sale_skus(
        &self,
        organization: OrganizationId,
        skus: &[SkuId],
    ) -> impl Future<Output = AppResult<std::collections::BTreeSet<SkuId>>> + Send;

    /// VAT percent in force today on each SKU's product, from the approved invoicing and tax
    /// settings; 0 while none are approved. Credit counts orders with VAT (finance Q3).
    fn vat_rates(
        &self,
        organization: OrganizationId,
        skus: &[SkuId],
    ) -> impl Future<Output = AppResult<std::collections::BTreeMap<SkuId, Decimal>>> + Send;

    /// Open order value with VAT: what is not yet delivered and what is delivered but not on
    /// an issued invoice (rule 9; finance Q3), excluding `except`.
    fn open_orders_value(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        except: Option<SalesOrderId>,
    ) -> impl Future<Output = AppResult<Decimal>> + Send;
}
