//! Sales orders (plan `sales-orders`, phase 2; rules 1–9).
//!
//! Who does what, at the selling site:
//! - write, edit and cancel a draft: `sales.order.create`;
//! - confirm, cancel what is left of a confirmed order, extend a hold, allocate backorders:
//!   `sales.order.confirm` (reserving stock there, ADR 0015);
//! - decide a price exception: `pricing.override` (sales supervisor, head of branch);
//! - decide a credit exception: `sales.order.approve_exception` (head of the selling branch) or
//!   `customers.credit.approve` (the director), BD-06;
//! - decide a licence exception: `sales.order.approve_exception` (head of branch), BD-56;
//!
//! never by anyone who wrote, edited or confirmed the order (`SELF_APPROVAL`, held in the
//! database too). Orders are read by whoever holds one of these at the site, and by the
//! director (credit approver) everywhere.
//!
//! Prices: agreement → selling branch list → organization list at the customer's level, no
//! fallback (BD-55); a line may carry a price typed by hand with a reason, which always needs
//! approval; a price in force under the site's minimum needs approval too. Prices are frozen at
//! confirmation (a draft prints as a quotation at today's prices, BD-57).

use std::collections::{BTreeMap, BTreeSet};

use medina_domain::finance::bill::cents;
use medina_domain::identity::Permission;
use medina_domain::inventory::reservations::AWAITING_APPROVAL_HOLD;
use medina_domain::organization::BranchKind;
use medina_domain::pricing::{PriceCheck, Seller};
use medina_domain::sales::credit;
use medina_domain::sales::customers::{
    CustomerStatus, CustomerType, LicenceStatus, PaymentTerms, licence_blocks_sale, licence_status,
};
use medina_domain::sales::orders::{
    self as rules, ExceptionDecision, ExceptionKind, ExceptionStatus, Fulfilment, MAX_LINES,
    OrderChannel, OrderError, OrderStatus, ShortAction, order_code,
};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, OrderExceptionId, SalesOrderAttachmentId, SalesOrderId, SkuId, UserId,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use time::{Date, OffsetDateTime};

use crate::context::CommandMeta;
use crate::customers::get_customer;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::costing::CostStore;
use crate::ports::credit::{CreditFigures, CreditStore};
use crate::ports::customers::{Address, Customer, CustomerStore};
use crate::ports::pricing::{PriceSource, PriceStore};
use crate::ports::reservations::ReservationStore;
use crate::ports::sales_orders::{
    BackorderFilter, BackorderRow, CancelInput, ConfirmPlan, CreditCheck, DeliveryChange,
    DeliverySnapshot, DraftLine, DraftOrder, ExceptionDecisionInput, NewAttachment, NewException,
    OrderAttachment, OrderCall, OrderCommand, OrderEvent, OrderFilter, PricedLine, SalesOrder,
    SalesOrderStore, SalesOrderSummary,
};
use crate::ports::settings::SettingsStore;
use crate::ports::store::{Branch, OrganizationStore};
use crate::ports::transfers::TransferStore;
use crate::pricing::{can_read_cost, own_costs, own_of, priced, seller_at, settings_if_any};

/// Everything the order use cases read.
pub trait OrderStores:
    SalesOrderStore
    + CustomerStore
    + CreditStore
    + PriceStore
    + CostStore
    + TransferStore
    + SettingsStore
    + ReservationStore
    + OrganizationStore
{
}

impl<T> OrderStores for T where
    T: SalesOrderStore
        + CustomerStore
        + CreditStore
        + PriceStore
        + CostStore
        + TransferStore
        + SettingsStore
        + ReservationStore
        + OrganizationStore
{
}

const READ: [Permission; 4] = [
    Permission::OrderCreate,
    Permission::OrderConfirm,
    Permission::OrderApproveException,
    Permission::PriceOverride,
];

/// Whether the principal reads orders sold from `site`.
pub fn reads_at(principal: &Principal, site: BranchId) -> bool {
    principal.access.has(Permission::CustomersCreditApprove)
        // Finance confirms pay-first orders are paid, at every site.
        || principal.access.has(Permission::FinanceManage)
        || READ.iter().any(|p| principal.require_at(*p, site).is_ok())
}

fn order_field(e: OrderError, prefix: &str) -> AppError {
    AppError::field(format!("{prefix}{}", e.field), e.message)
}

fn push(errors: &mut Vec<FieldError>, prefix: &str, e: OrderError) {
    errors.push(FieldError {
        field: format!("{prefix}{}", e.field),
        message: e.message,
    });
}

// ---------------------------------------------------------------------------------------
// Assessment: what each line costs and what confirmation would do (preview and confirm)
// ---------------------------------------------------------------------------------------

/// One line as confirmation would treat it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineAssessment {
    pub line_no: i32,
    /// The price in force at the customer's level (or agreement); `None`: no price (BD-55).
    pub list_price: Option<Decimal>,
    pub source: Option<PriceSource>,
    /// What the line would be sold at: the override, else the price in force.
    pub unit_price: Option<Decimal>,
    /// Under the site's minimum; `None` when it cannot be checked (no cost or settings).
    pub below_minimum: Option<bool>,
    /// The site's minimum for the unit (cost readers only, BD-43).
    pub minimum_price: Option<Decimal>,
    /// Whole units free to reserve now at the site (lines of one SKU share the stock, in line
    /// order).
    pub available_units: i64,
    pub would_reserve: i64,
    pub would_short: i64,
    pub line_total: Option<Decimal>,
    /// A retail outlet may not buy this product: it is not flagged general sale (BD-58).
    pub not_general_sale: bool,
}

/// The credit test as it stands now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditAssessment {
    pub limit: Decimal,
    pub balance: Option<Decimal>,
    /// The customer's other open orders (rule 9).
    pub open_orders: Decimal,
    pub this_order: Decimal,
    pub used_after: Decimal,
    pub available_after: Decimal,
    pub over_limit: bool,
}

/// What confirming now would do (design O3 "what will happen").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub today: Date,
    pub lines: Vec<LineAssessment>,
    /// Excluding VAT, as prices are.
    pub total: Decimal,
    /// VAT on `total` at today's rates; the invoice fixes it at delivery.
    pub vat: Decimal,
    /// `None`: a cash customer (no limit, or cash terms): no credit test.
    pub credit: Option<CreditAssessment>,
    pub customer_status: CustomerStatus,
    pub licence_status: LicenceStatus,
    /// Exceptions confirmation would raise, in order: prices, credit, licence, payment.
    pub exceptions: Vec<ExceptionKind>,
    /// Codes that stop confirmation outright: `NO_PRICE`, `NOT_GENERAL_SALE`,
    /// `CUSTOMER_ON_HOLD`, `CUSTOMER_BLOCKED`.
    pub blockers: Vec<&'static str>,
}

fn source_text(s: PriceSource) -> &'static str {
    match s {
        PriceSource::Agreement => "agreement",
        PriceSource::Branch => "branch",
        PriceSource::Organization => "organization",
    }
}

/// The minimum check of `price` for one unit of the line at the site, whoever asks.
async fn check_minimum<S: OrderStores>(
    store: &S,
    principal: &Principal,
    site: &Branch,
    sku: SkuId,
    per_unit: i64,
    price: Decimal,
) -> AppResult<PriceCheck> {
    let org = principal.organization_id();
    let seller = seller_at(Some(site));
    let average = store.sku_cost(org, sku).await?.and_then(|c| c.average_cost);
    let own = match seller {
        Seller::Branch => own_of(
            &own_costs(store, org, &[sku], &[site.id]).await?,
            Some(site.id),
            sku,
        ),
        Seller::Organization => None,
    };
    let settings = settings_if_any(store, principal).await?.map(|s| s.1);
    Ok(priced(
        price,
        average,
        own,
        per_unit,
        seller,
        settings.as_ref(),
    ))
}

async fn assess<S: OrderStores>(
    store: &S,
    principal: &Principal,
    order: &SalesOrder,
    customer: &Customer,
    site: &Branch,
) -> AppResult<Assessment> {
    let org = principal.organization_id();
    let today = store.local_date(org, Some(site.id)).await?;
    let skus: Vec<SkuId> = {
        let mut s: Vec<SkuId> = order.lines.iter().map(|l| l.sku_id).collect();
        s.sort();
        s.dedup();
        s
    };
    let mut free: BTreeMap<SkuId, i64> = store
        .availability(org, site.id, &skus)
        .await?
        .into_iter()
        .map(|a| (a.sku_id, a.available_to_promise))
        .collect();
    let costs = can_read_cost(principal);
    // BD-58: a retail outlet buys general sale products only.
    let general_sale = if customer.customer_type == CustomerType::RetailOutlet {
        Some(store.general_sale_skus(org, &skus).await?)
    } else {
        None
    };
    let mut lines = Vec::with_capacity(order.lines.len());
    let mut total = Decimal::ZERO;
    let mut blockers = Vec::new();
    let mut exceptions = Vec::new();
    for l in &order.lines {
        let prices = store
            .customer_prices(
                org,
                customer.id,
                customer.price_level,
                site.id,
                l.sku_id,
                today,
            )
            .await?;
        let found = prices
            .into_iter()
            .find(|p| p.price.unit_code == l.unit_code);
        let list_price = found.as_ref().map(|p| p.price.price);
        let source = found.as_ref().map(|p| p.source);
        let unit_price = l.override_price.or(list_price);
        let check = match unit_price {
            Some(p) => Some(check_minimum(store, principal, site, l.sku_id, l.per_unit, p).await?),
            None => None,
        };
        let below_minimum = check.as_ref().and_then(|c| c.below_minimum);
        if list_price.is_none() && l.override_price.is_none() && !blockers.contains(&"NO_PRICE") {
            blockers.push("NO_PRICE");
        }
        let not_general_sale = general_sale
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(&l.sku_id));
        if not_general_sale && !blockers.contains(&"NOT_GENERAL_SALE") {
            blockers.push("NOT_GENERAL_SALE");
        }
        if l.override_price.is_some() || below_minimum == Some(true) {
            exceptions.push(ExceptionKind::Price);
        }
        let pool = free.entry(l.sku_id).or_default();
        let available_units = (*pool / l.per_unit).max(0);
        let would_reserve = rules::reservable_units(*pool, l.per_unit, l.quantity);
        *pool -= would_reserve * l.per_unit;
        let line_total = unit_price.map(|p| rules::line_total(p, l.quantity));
        if let Some(t) = line_total {
            total += t;
        }
        lines.push(LineAssessment {
            line_no: l.line_no,
            list_price,
            source,
            unit_price,
            below_minimum,
            minimum_price: if costs {
                check.and_then(|c| c.minimum_price)
            } else {
                None
            },
            available_units,
            would_reserve,
            would_short: l.quantity - would_reserve,
            line_total,
            not_general_sale,
        });
    }
    total.rescale(2);
    let rates = store.vat_rates(org, &skus).await?;
    let vat = vat_on(
        &rates,
        lines
            .iter()
            .zip(&order.lines)
            .filter_map(|(a, l)| a.line_total.map(|t| (l.sku_id, t))),
    );
    let figures = crate::credit::figures(store, principal, &[customer.id])
        .await?
        .remove(&customer.id)
        .unwrap_or_default();
    let credit = match credit_limit(customer, &figures) {
        None => None,
        Some(limit) => {
            let open = store
                .open_orders_value(org, customer.id, Some(order.id))
                .await?;
            // What the order adds to credit used: with VAT (finance Q3).
            let this_order = total + vat;
            let balance = figures.balance.as_ref().map(|b| b.balance);
            let position = credit::position(Some(limit), balance, open + this_order);
            if position.over_limit {
                exceptions.push(ExceptionKind::Credit);
            }
            Some(CreditAssessment {
                limit,
                balance,
                open_orders: open,
                this_order,
                used_after: position.used,
                available_after: position.available.unwrap_or_default(),
                over_limit: position.over_limit,
            })
        }
    };
    let licence = licence_status(customer.ppb_licence_expires_on, today);
    // A retail outlet holds no pharmacy licence, so none can block it (BD-58).
    if customer.customer_type != CustomerType::RetailOutlet
        && licence_blocks_sale(customer.ppb_licence_expires_on, today, None)
    {
        exceptions.push(ExceptionKind::Licence);
    }
    // A pay-first customer: finance confirms the money is in before the order goes out.
    if customer.payment_terms == PaymentTerms::Cash {
        exceptions.push(ExceptionKind::Payment);
    }
    match customer.status {
        CustomerStatus::OnHold => blockers.push("CUSTOMER_ON_HOLD"),
        CustomerStatus::Blocked => blockers.push("CUSTOMER_BLOCKED"),
        CustomerStatus::Active => {}
    }
    exceptions.dedup();
    Ok(Assessment {
        today,
        lines,
        total,
        vat,
        credit,
        customer_status: customer.status,
        licence_status: licence,
        exceptions,
        blockers,
    })
}

/// VAT on lines of (SKU, amount excluding VAT), rounded to cents on each line as the credit
/// test does (finance Q3).
fn vat_on(
    rates: &BTreeMap<SkuId, Decimal>,
    lines: impl Iterator<Item = (SkuId, Decimal)>,
) -> Decimal {
    let mut vat: Decimal = lines
        .map(|(sku, net)| {
            cents(net * rates.get(&sku).copied().unwrap_or_default() / Decimal::ONE_HUNDRED)
        })
        .sum();
    vat.rescale(2);
    vat
}

/// The limit the credit test uses: none for a cash customer (cash terms, or no limit set).
fn credit_limit(customer: &Customer, figures: &CreditFigures) -> Option<Decimal> {
    if customer.payment_terms == PaymentTerms::Cash {
        return None;
    }
    figures.credit_limit
}

// ---------------------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------------------

/// An order as one reader sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderView {
    pub order: SalesOrder,
    pub site: Branch,
    pub customer_code: String,
    pub customer_name: String,
    /// Excluding VAT, as prices are.
    pub total: Decimal,
    /// VAT on `total` at today's rates; the invoice fixes it at delivery.
    pub vat: Decimal,
    /// Awaiting approval and the hold has run out: confirm it again.
    pub hold_expired: bool,
    /// What confirming would do now: for a draft, or an order whose hold ran out, when the
    /// caller may confirm or write orders at the site.
    pub preview: Option<Assessment>,
    /// The pending exceptions the caller may decide (not a maker, holds the permission).
    pub decidable: Vec<OrderExceptionId>,
    /// The files kept with the order, oldest first.
    pub attachments: Vec<OrderAttachment>,
    /// The calls linked to the order (taken in, or followed up), oldest first.
    pub calls: Vec<OrderCall>,
    /// The caller may change the delivery now (rights, status, not on a delivery run).
    pub can_change_delivery: bool,
    /// The caller may attach files now.
    pub can_attach: bool,
}

fn hold_expired(o: &SalesOrder, now: OffsetDateTime) -> bool {
    o.status == OrderStatus::AwaitingApproval && o.hold_expires_at.is_some_and(|h| h <= now)
}

/// Whether the caller may decide an exception of this kind at the site.
pub fn may_decide_kind(principal: &Principal, kind: ExceptionKind, site: BranchId) -> bool {
    match kind {
        ExceptionKind::Price => principal
            .require_at(Permission::PriceOverride, site)
            .is_ok(),
        ExceptionKind::Credit => {
            principal.access.has(Permission::CustomersCreditApprove)
                || principal
                    .require_at(Permission::OrderApproveException, site)
                    .is_ok()
        }
        ExceptionKind::Licence => principal
            .require_at(Permission::OrderApproveException, site)
            .is_ok(),
        ExceptionKind::Payment => principal.access.has(Permission::FinanceManage),
    }
}

async fn site_of<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    id: BranchId,
) -> AppResult<Branch> {
    store
        .get_branch(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("branch"))
}

async fn view<S: OrderStores>(
    store: &S,
    principal: &Principal,
    order: SalesOrder,
) -> AppResult<OrderView> {
    let site = site_of(store, principal, order.site_id).await?;
    let now = OffsetDateTime::now_utc();
    let expired = hold_expired(&order, now);
    let (code, name) = match (&order.customer_code, &order.customer_name) {
        (Some(c), Some(n)) => (c.clone(), n.clone()),
        _ => {
            let c = store
                .get_customer(principal.organization_id(), order.customer_id)
                .await?
                .ok_or(AppError::NotFound("customer"))?;
            (c.code, c.name)
        }
    };
    let writes = principal
        .require_at(Permission::OrderCreate, site.id)
        .is_ok()
        || principal
            .require_at(Permission::OrderConfirm, site.id)
            .is_ok();
    let preview =
        if writes && (order.status == OrderStatus::Draft || expired) && !order.lines.is_empty() {
            match get_customer(store, principal, order.customer_id).await {
                Ok(customer) => Some(assess(store, principal, &order, &customer, &site).await?),
                Err(AppError::Forbidden(_)) => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
    let decidable =
        if order.status == OrderStatus::AwaitingApproval && !order.is_maker(principal.user_id) {
            order
                .exceptions
                .iter()
                .filter(|e| e.status == ExceptionStatus::Pending)
                .filter(|e| may_decide_kind(principal, e.kind, site.id))
                .map(|e| e.id)
                .collect()
        } else {
            Vec::new()
        };
    let org = principal.organization_id();
    let (total, vat) = match &preview {
        Some(p) if order.status == OrderStatus::Draft => (p.total, p.vat),
        _ => {
            let skus: BTreeSet<SkuId> = order.lines.iter().map(|l| l.sku_id).collect();
            let rates = store
                .vat_rates(org, &skus.into_iter().collect::<Vec<_>>())
                .await?;
            (order.total(), vat_on(&rates, order.line_totals()))
        }
    };
    let attachments = store.list_attachments(org, order.id).await?;
    let calls = store.order_calls(org, order.id).await?;
    let can_change_delivery = writes
        && rules::delivery_changeable(order.status, false)
        && !store.on_delivery_run(org, order.id).await?;
    let can_attach = writes
        && order.status != OrderStatus::Cancelled
        && attachments.len() < rules::MAX_ATTACHMENTS;
    Ok(OrderView {
        customer_code: code,
        customer_name: name,
        total,
        vat,
        hold_expired: expired,
        preview,
        decidable,
        attachments,
        calls,
        can_change_delivery,
        can_attach,
        site,
        order,
    })
}

async fn load<S: SalesOrderStore>(
    store: &S,
    principal: &Principal,
    id: SalesOrderId,
) -> AppResult<SalesOrder> {
    let o = store
        .get_order(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    if !reads_at(principal, o.site_id) {
        return Err(AppError::NotFound("sales order"));
    }
    Ok(o)
}

pub async fn get<S: OrderStores>(
    store: &S,
    principal: &Principal,
    id: SalesOrderId,
) -> AppResult<OrderView> {
    let o = load(store, principal, id).await?;
    view(store, principal, o).await
}

/// A retry of a command that already went through returns its stored result before any check
/// that depends on the order's state now (its status, the customer's status): the order may
/// have moved on since. The caller must still read the order ([`load`]) and the key must be
/// their own (the store refuses another actor's).
async fn replay<S: OrderStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    command: OrderCommand,
) -> AppResult<Option<OrderView>> {
    match store.replayed(meta, command).await? {
        Some(o) => Ok(Some(view(store, principal, o).await?)),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------------------
// Drafts
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftLineInput {
    pub sku: SkuId,
    pub unit_code: String,
    pub quantity: i64,
    /// Default: backorder.
    pub if_short: Option<ShortAction>,
    pub override_price: Option<String>,
    pub override_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftInput {
    pub customer: CustomerId,
    pub site: BranchId,
    pub channel: OrderChannel,
    pub source_reference: Option<String>,
    /// Who received the order (a member of the organization).
    pub received_by: Option<UserId>,
    /// Who the sale is credited to (holds `sales.order.create` at the site); default: the
    /// caller.
    pub salesperson: Option<UserId>,
    /// The customer's own purchase order number (up to 100 characters).
    pub customer_po: Option<String>,
    /// The email subject (up to 200 characters).
    pub source_subject: Option<String>,
    pub fulfilment: Fulfilment,
    /// The customer's address label; default: its default address.
    pub delivery_label: Option<String>,
    /// Where to deliver, as typed; wins over the label (see `delivery_at`).
    pub delivery_address: Option<String>,
    pub requested_delivery_on: Option<Date>,
    pub note: Option<String>,
    pub lines: Vec<DraftLineInput>,
}

/// Letters and digits in lower case, single spaces: two spellings of one place compare equal.
fn place_key(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The customer's address a typed place is: the address alone, or with its town.
fn known_place<'a>(customer: &'a Customer, typed: &str) -> Option<&'a Address> {
    let key = place_key(typed);
    customer.addresses.iter().find(|a| {
        place_key(&a.address) == key
            || a.town
                .as_deref()
                .is_some_and(|t| place_key(&format!("{} {t}", a.address)) == key)
    })
}

/// The first of "Address 2", "Address 3" … no address of the customer is called.
fn new_place_label(customer: &Customer) -> String {
    (customer.addresses.len() + 1..)
        .map(|n| format!("Address {n}"))
        .find(|l| {
            !customer
                .addresses
                .iter()
                .any(|a| a.label.eq_ignore_ascii_case(l))
        })
        .unwrap_or_else(|| "Address".into())
}

/// The delivery snapshot when the place may be typed (walkthrough 2026-12-19): typed text that
/// is one of the customer's addresses takes that address with its town and route; other text
/// is a new place, kept on the order as typed and saved to the customer at confirmation
/// (`remember_delivery`). With no text, `delivery_for` decides by label.
pub fn delivery_at(
    customer: &Customer,
    fulfilment: Fulfilment,
    label: Option<&str>,
    typed: Option<&str>,
) -> Result<Option<DeliverySnapshot>, FieldError> {
    let typed = typed.map(str::trim).filter(|t| !t.is_empty());
    let (Fulfilment::Delivery, Some(typed)) = (fulfilment, typed) else {
        return delivery_for(customer, fulfilment, label);
    };
    if let Some(a) = known_place(customer, typed) {
        return Ok(Some(DeliverySnapshot {
            label: a.label.clone(),
            address: a.address.clone(),
            town: a.town.clone(),
            route_id: a.route_id,
        }));
    }
    if typed.chars().count() > 300 {
        return Err(FieldError {
            field: "delivery_address".into(),
            message: "must be 300 characters at most".into(),
        });
    }
    Ok(Some(DeliverySnapshot {
        label: new_place_label(customer),
        address: typed.to_owned(),
        town: None,
        route_id: None,
    }))
}

/// Saves the place a confirmed order goes to as an address of the customer when it is not one
/// yet, so the next order offers it. The salesperson decided the place on the order, so this
/// needs no `customers.manage`. Best effort: a full address list or a customer edited at the
/// same moment leaves the order as it is and the customer unchanged.
async fn remember_delivery<S: OrderStores>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    customer: &Customer,
    delivery: &DeliverySnapshot,
) {
    if known_place(customer, &delivery.address).is_some()
        || customer.addresses.len() >= medina_domain::sales::customers::MAX_ADDRESSES
    {
        return;
    }
    let taken = customer
        .addresses
        .iter()
        .any(|a| a.label.eq_ignore_ascii_case(&delivery.label));
    let label = if taken {
        new_place_label(customer)
    } else {
        delivery.label.clone()
    };
    let saved = crate::customers::add_address(
        store,
        principal,
        request_id,
        customer,
        crate::customers::AddressInput {
            label,
            address: delivery.address.clone(),
            town: delivery.town.clone(),
            route_id: delivery.route_id,
            delivery_days: Vec::new(),
            is_default: customer.addresses.is_empty(),
        },
    )
    .await;
    if let Err(error) = saved {
        tracing::warn!(customer = %customer.code, %error, "delivery place not saved to the customer");
    }
}

/// The delivery address snapshot for `fulfilment`: collect has none; delivery takes the
/// customer's address with `label` (any case), else its default address, else its first.
pub fn delivery_for(
    customer: &Customer,
    fulfilment: Fulfilment,
    label: Option<&str>,
) -> Result<Option<DeliverySnapshot>, FieldError> {
    let wanted = label.map(str::trim).filter(|l| !l.is_empty());
    match fulfilment {
        Fulfilment::Collect => match wanted {
            Some(_) => Err(FieldError {
                field: "delivery_label".into(),
                message: "an order collected at the branch has no delivery address".into(),
            }),
            None => Ok(None),
        },
        Fulfilment::Delivery => {
            let found = match wanted {
                Some(label) => customer
                    .addresses
                    .iter()
                    .find(|a| a.label.eq_ignore_ascii_case(label)),
                None => customer
                    .addresses
                    .iter()
                    .find(|a| a.is_default)
                    .or(customer.addresses.first()),
            };
            match found {
                Some(a) => Ok(Some(DeliverySnapshot {
                    label: a.label.clone(),
                    address: a.address.clone(),
                    town: a.town.clone(),
                    route_id: a.route_id,
                })),
                None => Err(FieldError {
                    field: "delivery_label".into(),
                    message: if wanted.is_some() {
                        "is not an address of this customer".into()
                    } else {
                        "the customer has no delivery address: add one, or collect at the branch"
                            .into()
                    },
                }),
            }
        }
    }
}

/// Checks a whole draft and resolves its units and delivery address.
async fn checked_draft<S: OrderStores>(
    store: &S,
    principal: &Principal,
    input: &DraftInput,
) -> AppResult<(DraftOrder, Branch)> {
    let site = site_of(store, principal, input.site).await?;
    principal.require_at(Permission::OrderCreate, site.id)?;
    if !site.active || !matches!(site.kind, BranchKind::MainWarehouse | BranchKind::Branch) {
        return Err(AppError::field(
            "site_id",
            "orders are sold from an active branch or the main warehouse",
        ));
    }
    let customer = get_customer(store, principal, input.customer).await?;
    if customer.status == CustomerStatus::Blocked {
        return Err(AppError::Precondition {
            code: "CUSTOMER_BLOCKED",
            message: format!("{} is blocked: no new orders", customer.name),
        });
    }
    let mut errors = Vec::new();
    let source_reference =
        rules::optional_text("source_reference", input.source_reference.as_deref(), 200)
            .map_err(|e| push(&mut errors, "", e))
            .ok()
            .flatten();
    let note = rules::optional_text("note", input.note.as_deref(), 1000)
        .map_err(|e| push(&mut errors, "", e))
        .ok()
        .flatten();
    let customer_po = rules::optional_text(
        "customer_po",
        input.customer_po.as_deref(),
        rules::MAX_CUSTOMER_PO,
    )
    .map_err(|e| push(&mut errors, "", e))
    .ok()
    .flatten();
    let source_subject = rules::optional_text(
        "source_subject",
        input.source_subject.as_deref(),
        rules::MAX_SOURCE_SUBJECT,
    )
    .map_err(|e| push(&mut errors, "", e))
    .ok()
    .flatten();
    let org = principal.organization_id();
    if let Some(user) = input.received_by
        && !store.is_member(org, user).await?
    {
        errors.push(FieldError {
            field: "received_by".into(),
            message: "is not a member of the organization".into(),
        });
    }
    let salesperson = input.salesperson.unwrap_or(principal.user_id);
    if salesperson != principal.user_id && !store.may_sell_at(org, salesperson, site.id).await? {
        errors.push(FieldError {
            field: "salesperson_id".into(),
            message: "does not take orders at this site (sales.order.create)".into(),
        });
    }
    let delivery = match delivery_at(
        &customer,
        input.fulfilment,
        input.delivery_label.as_deref(),
        input.delivery_address.as_deref(),
    ) {
        Ok(d) => d,
        Err(e) => {
            errors.push(e);
            None
        }
    };
    if input.lines.len() > MAX_LINES {
        errors.push(FieldError {
            field: "lines".into(),
            message: format!("at most {MAX_LINES} lines"),
        });
    }
    let mut lines = Vec::with_capacity(input.lines.len());
    let mut seen = std::collections::BTreeSet::new();
    for (i, l) in input.lines.iter().enumerate() {
        let prefix = format!("lines[{i}].");
        if let Err(e) = rules::quantity(l.quantity) {
            push(&mut errors, &prefix, e);
        }
        let unit_code = l.unit_code.trim().to_owned();
        if !seen.insert((l.sku, unit_code.to_lowercase())) {
            errors.push(FieldError {
                field: format!("lines[{i}]"),
                message: "repeats a SKU and unit: add the quantities on one line".into(),
            });
        }
        let override_price = match l
            .override_price
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            None => None,
            Some(raw) => rules::override_price(raw)
                .map_err(|e| push(&mut errors, &prefix, e))
                .ok(),
        };
        let override_reason =
            rules::optional_text("override_reason", l.override_reason.as_deref(), 500)
                .map_err(|e| push(&mut errors, &prefix, e))
                .ok()
                .flatten();
        if l.override_price
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
            && override_reason.is_none()
        {
            errors.push(FieldError {
                field: format!("{prefix}override_reason"),
                message: "say why the price is set by hand".into(),
            });
        }
        if override_price.is_none()
            && override_reason.is_some()
            && l.override_price
                .as_deref()
                .is_none_or(|p| p.trim().is_empty())
        {
            errors.push(FieldError {
                field: format!("{prefix}override_price"),
                message: "give the price the reason is for".into(),
            });
        }
        let units = store.sale_units(org, l.sku).await?;
        if units.is_empty() {
            errors.push(FieldError {
                field: format!("{prefix}sku_id"),
                message: "no such SKU, or it is not sold yet".into(),
            });
            continue;
        }
        let Some(unit) = units
            .iter()
            .find(|u| u.unit_code.eq_ignore_ascii_case(&unit_code))
        else {
            errors.push(FieldError {
                field: format!("{prefix}unit_code"),
                message: format!(
                    "is not a sale unit of this SKU ({})",
                    units
                        .iter()
                        .map(|u| u.unit_code.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
            continue;
        };
        lines.push(DraftLine {
            sku: l.sku,
            unit_code: unit.unit_code.clone(),
            sku_uom_id: Some(unit.sku_uom_id),
            per_unit: unit.base_quantity,
            quantity: l.quantity,
            if_short: l.if_short.unwrap_or(ShortAction::Backorder),
            override_price,
            override_reason,
        });
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    Ok((
        DraftOrder {
            customer: customer.id,
            site: site.id,
            channel: input.channel,
            source_reference,
            received_by: input.received_by,
            salesperson,
            customer_po,
            source_subject,
            fulfilment: input.fulfilment,
            delivery,
            requested_delivery_on: input.requested_delivery_on,
            note,
            lines,
        },
        site,
    ))
}

/// Writes a draft order. Needs `sales.order.create` at the selling site and `customers.read`;
/// a blocked customer gets no new orders.
pub async fn create<S: OrderStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    input: &DraftInput,
) -> AppResult<OrderView> {
    let (draft, _) = checked_draft(store, principal, input).await?;
    let o = store.create_order(meta, &draft).await?;
    view(store, principal, o).await
}

/// Replaces a draft whole, at its version (a stale version is 409). Needs `sales.order.create`
/// at the order's site and at the new one.
pub async fn replace<S: OrderStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    expected_version: i32,
    input: &DraftInput,
) -> AppResult<OrderView> {
    let o = load(store, principal, id).await?;
    principal.require_at(Permission::OrderCreate, o.site_id)?;
    if o.customer_id != input.customer {
        return Err(AppError::field(
            "customer_id",
            "an order's customer never changes: start a new order",
        ));
    }
    let (draft, _) = checked_draft(store, principal, input).await?;
    let o = store
        .replace_draft(meta, id, expected_version, &draft)
        .await?;
    view(store, principal, o).await
}

// ---------------------------------------------------------------------------------------
// Confirmation and approvals
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfirmInput {
    pub expected_version: i32,
    /// Why the order may go over the credit limit (asks for a credit exception).
    pub credit_reason: Option<String>,
    /// Why the order may go ahead with an expired licence (asks a head of branch).
    pub licence_reason: Option<String>,
}

/// Confirms a draft (or an order whose approval hold ran out): freezes prices, reserves stock
/// earliest expiry first, and confirms it or sends it for approval. Needs
/// `sales.order.confirm` at the site and an `Idempotency-Key`; a retry returns the same order.
pub async fn confirm<S: OrderStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    input: &ConfirmInput,
) -> AppResult<OrderView> {
    let o = load(store, principal, id).await?;
    principal.require_at(Permission::OrderConfirm, o.site_id)?;
    if let Some(v) = replay(store, principal, meta, OrderCommand::Confirm).await? {
        return Ok(v);
    }
    let now = OffsetDateTime::now_utc();
    let again = hold_expired(&o, now);
    if o.status != OrderStatus::Draft && !again {
        return Err(AppError::InvalidState(format!(
            "{} is {}; only a draft, or an order whose approval hold ran out, is confirmed",
            order_code(o.number),
            o.status
        )));
    }
    if o.lines.is_empty() {
        return Err(AppError::field(
            "lines",
            "add at least one line before confirming",
        ));
    }
    let site = site_of(store, principal, o.site_id).await?;
    let customer = get_customer(store, principal, o.customer_id).await?;
    let a = assess(store, principal, &o, &customer, &site).await?;
    if a.blockers.contains(&"CUSTOMER_BLOCKED") {
        return Err(AppError::Precondition {
            code: "CUSTOMER_BLOCKED",
            message: format!("{} is blocked: no orders are confirmed", customer.name),
        });
    }
    if a.blockers.contains(&"CUSTOMER_ON_HOLD") {
        return Err(AppError::Precondition {
            code: "CUSTOMER_ON_HOLD",
            message: format!(
                "{} is on hold{}: the order stays a draft until the hold is lifted",
                customer.name,
                customer
                    .status_reason
                    .as_deref()
                    .map(|r| format!(" ({r})"))
                    .unwrap_or_default()
            ),
        });
    }
    let unpriced: Vec<String> = o
        .lines
        .iter()
        .zip(&a.lines)
        .filter(|(_, l)| l.unit_price.is_none())
        .map(|(o, _)| format!("line {} ({})", o.line_no, o.unit_code))
        .collect();
    if !unpriced.is_empty() {
        return Err(AppError::Precondition {
            code: "NO_PRICE",
            message: format!(
                "no price at the customer's level for {}: finance sets one first (no fallback, BD-55)",
                unpriced.join(", ")
            ),
        });
    }
    let restricted: Vec<String> = o
        .lines
        .iter()
        .zip(&a.lines)
        .filter(|(_, l)| l.not_general_sale)
        .map(|(o, _)| format!("line {}", o.line_no))
        .collect();
    if !restricted.is_empty() {
        return Err(AppError::Precondition {
            code: "NOT_GENERAL_SALE",
            message: format!(
                "{} is a retail outlet and buys general sale products only (BD-58): remove {}",
                customer.name,
                restricted.join(", ")
            ),
        });
    }
    let mut exceptions = Vec::new();
    let mut priced_lines = Vec::with_capacity(o.lines.len());
    for (l, x) in o.lines.iter().zip(&a.lines) {
        let unit_price = x
            .unit_price
            .ok_or_else(|| AppError::internal("unpriced line"))?;
        let source = if l.override_price.is_some() {
            "override"
        } else {
            x.source.map(source_text).unwrap_or("organization")
        };
        priced_lines.push(PricedLine {
            line_no: l.line_no,
            unit_price,
            source: source.into(),
            list_price: x.list_price,
            below_minimum: x.below_minimum,
        });
        if l.override_price.is_some() || x.below_minimum == Some(true) {
            exceptions.push(NewException {
                kind: ExceptionKind::Price,
                line_no: Some(l.line_no),
                reason: l.override_reason.clone().unwrap_or_else(|| {
                    "the price in force is under the selling site's minimum".into()
                }),
                detail: json!({
                    "price": unit_price.to_string(),
                    "list_price": x.list_price.map(|p| p.to_string()),
                    "below_minimum": x.below_minimum,
                    "quantity": l.quantity,
                    "unit_code": l.unit_code,
                }),
            });
        }
    }
    if a.exceptions.contains(&ExceptionKind::Licence) {
        let reason = rules::reason("licence_reason", input.licence_reason.as_deref()).map_err(|_| {
            AppError::field(
                "licence_reason",
                format!(
                    "{}'s PPB licence expired{}: give a reason to ask a head of branch to let the order go ahead",
                    customer.name,
                    customer
                        .ppb_licence_expires_on
                        .map(|d| format!(" on {d}"))
                        .unwrap_or_default()
                ),
            )
        })?;
        exceptions.push(NewException {
            kind: ExceptionKind::Licence,
            line_no: None,
            reason,
            detail: json!({
                "expires_on": customer.ppb_licence_expires_on.map(|d| d.to_string()),
                "licence": customer.ppb_licence,
            }),
        });
    }
    if a.exceptions.contains(&ExceptionKind::Payment) {
        let due = a.total + a.vat;
        exceptions.push(NewException {
            kind: ExceptionKind::Payment,
            line_no: None,
            reason: format!(
                "{} pays first: finance confirms KES {due} is paid in full before the order goes out",
                customer.name
            )
            .chars()
            .take(500)
            .collect(),
            detail: json!({
                "amount_due": due.to_string(),
                "total": a.total.to_string(),
                "vat": a.vat.to_string(),
            }),
        });
    }
    let credit = match &a.credit {
        None => None,
        Some(c) => Some(CreditCheck {
            limit: c.limit,
            balance: c.balance,
            reason: rules::optional_text("credit_reason", input.credit_reason.as_deref(), 500)
                .map_err(|e| order_field(e, ""))?,
        }),
    };
    let plan = ConfirmPlan {
        expected_version: input.expected_version,
        customer_code: customer.code.clone(),
        customer_name: customer.name.clone(),
        price_level: customer.price_level,
        lines: priced_lines,
        exceptions,
        credit,
        hold_until: now + AWAITING_APPROVAL_HOLD,
    };
    let o = store.confirm_order(meta, id, &plan).await?;
    if let Some(delivery) = &o.delivery {
        remember_delivery(
            store,
            principal,
            meta.request_id.clone(),
            &customer,
            delivery,
        )
        .await;
    }
    view(store, principal, o).await
}

/// Approves or rejects one exception. Needs the kind's permission at the site (see the module
/// notes), never by a maker of the order; a rejection and a credit or licence approval need a
/// comment.
pub async fn decide<S: OrderStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    input: &ExceptionDecisionInput,
) -> AppResult<OrderView> {
    let o = load(store, principal, id).await?;
    if let Some(v) = replay(store, principal, meta, OrderCommand::Decide).await? {
        return Ok(v);
    }
    let exception = o
        .exceptions
        .iter()
        .find(|e| e.id == input.exception)
        .ok_or(AppError::NotFound("order exception"))?;
    if !may_decide_kind(principal, exception.kind, o.site_id) {
        return Err(AppError::Forbidden(match exception.kind {
            ExceptionKind::Price => "deciding a price exception needs pricing.override at the selling site".into(),
            ExceptionKind::Credit => "a credit exception is decided by the head of the selling branch (sales.order.approve_exception) or the director (customers.credit.approve)".into(),
            ExceptionKind::Licence => "an expired licence is overridden by the head of the selling branch (sales.order.approve_exception)".into(),
            ExceptionKind::Payment => "finance confirms a pay-first order is paid (finance.manage)".into(),
        }));
    }
    if o.is_maker(principal.user_id) {
        return Err(AppError::SelfApproval);
    }
    let comment = rules::optional_text("comment", input.comment.as_deref(), 1000)
        .map_err(|e| order_field(e, ""))?;
    let needs_comment = input.decision == ExceptionDecision::Reject
        || matches!(
            exception.kind,
            ExceptionKind::Credit | ExceptionKind::Licence | ExceptionKind::Payment
        );
    if needs_comment && comment.is_none() {
        return Err(AppError::field(
            "comment",
            if exception.kind == ExceptionKind::Payment
                && input.decision == ExceptionDecision::Approve
            {
                "give the payment reference (the M-Pesa code, cheque or bank reference)"
            } else {
                "say why"
            },
        ));
    }
    if input.decision == ExceptionDecision::Approve {
        let customer = get_customer(store, principal, o.customer_id).await?;
        if customer.status != CustomerStatus::Active {
            return Err(AppError::Precondition {
                code: if customer.status == CustomerStatus::Blocked {
                    "CUSTOMER_BLOCKED"
                } else {
                    "CUSTOMER_ON_HOLD"
                },
                message: format!(
                    "{} is {}: the order cannot be confirmed now",
                    customer.name, customer.status
                ),
            });
        }
    }
    let input = ExceptionDecisionInput {
        comment,
        ..input.clone()
    };
    let o = store.decide_exception(meta, id, &input).await?;
    view(store, principal, o).await
}

/// Cancels a draft, an order, or what is left of one line, with a reason; reservations are
/// released exactly. A draft needs `sales.order.create`, anything after `sales.order.confirm`.
pub async fn cancel<S: OrderStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    input: &CancelInput,
) -> AppResult<OrderView> {
    let o = load(store, principal, id).await?;
    if let Some(v) = replay(store, principal, meta, OrderCommand::Cancel).await? {
        return Ok(v);
    }
    let permission = if o.status == OrderStatus::Draft {
        Permission::OrderCreate
    } else {
        Permission::OrderConfirm
    };
    principal.require_at(permission, o.site_id)?;
    let reason = rules::reason("reason", Some(&input.reason)).map_err(|e| order_field(e, ""))?;
    if input.line_no.is_some() && o.status == OrderStatus::Draft {
        return Err(AppError::field(
            "line_no",
            "edit the draft to remove a line",
        ));
    }
    let input = CancelInput {
        reason,
        ..input.clone()
    };
    let o = store.cancel_order(meta, id, &input).await?;
    view(store, principal, o).await
}

/// Holds an order awaiting approval for another 4 hours from now (BD-08). Needs
/// `sales.order.confirm` at the site; refused once the hold has run out.
pub async fn extend_hold<S: OrderStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    expected_version: i32,
) -> AppResult<OrderView> {
    let o = load(store, principal, id).await?;
    principal.require_at(Permission::OrderConfirm, o.site_id)?;
    if let Some(v) = replay(store, principal, meta, OrderCommand::ExtendHold).await? {
        return Ok(v);
    }
    let until = OffsetDateTime::now_utc() + AWAITING_APPROVAL_HOLD;
    let o = store.extend_hold(meta, id, expected_version, until).await?;
    view(store, principal, o).await
}

/// Reserves stock for a backordered line now (BD-57: staff allocate; nothing reserves on its
/// own). Needs `sales.order.confirm` at the site.
pub async fn allocate<S: OrderStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    expected_version: i32,
    line_no: i32,
    quantity: Option<i64>,
) -> AppResult<OrderView> {
    let o = load(store, principal, id).await?;
    principal.require_at(Permission::OrderConfirm, o.site_id)?;
    if let Some(v) = replay(store, principal, meta, OrderCommand::Allocate).await? {
        return Ok(v);
    }
    if let Some(q) = quantity {
        rules::quantity(q).map_err(|e| order_field(e, ""))?;
    }
    let o = store
        .allocate_backorder(meta, id, expected_version, line_no, quantity)
        .await?;
    view(store, principal, o).await
}

// ---------------------------------------------------------------------------------------
// After confirmation: delivery, attachments, history
// ---------------------------------------------------------------------------------------

/// Whether the caller writes or confirms orders at `site`.
fn writes_at(principal: &Principal, site: BranchId) -> bool {
    principal.require_at(Permission::OrderCreate, site).is_ok()
        || principal.require_at(Permission::OrderConfirm, site).is_ok()
}

fn require_writes(principal: &Principal, site: BranchId, doing: &str) -> AppResult<()> {
    if writes_at(principal, site) {
        Ok(())
    } else {
        Err(AppError::Forbidden(format!(
            "{doing} needs sales.order.create or sales.order.confirm at the selling site"
        )))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryInput {
    pub expected_version: i32,
    pub fulfilment: Fulfilment,
    /// The customer's address label; default: its default address.
    pub delivery_label: Option<String>,
    pub requested_delivery_on: Option<Date>,
}

/// Changes how a confirmed order reaches the customer: delivery to one of the customer's
/// addresses (straight from the selling site) or collection, and the requested date. Allowed
/// while the order awaits approval, is confirmed, being picked or packed, until it is put on a
/// delivery run. Needs `sales.order.create` or `sales.order.confirm` at the site and an
/// `Idempotency-Key`; a stale version is 409. Audited.
pub async fn change_delivery<S: OrderStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    input: &DeliveryInput,
) -> AppResult<OrderView> {
    let o = load(store, principal, id).await?;
    require_writes(principal, o.site_id, "changing an order's delivery")?;
    if let Some(v) = replay(store, principal, meta, OrderCommand::ChangeDelivery).await? {
        return Ok(v);
    }
    if o.status == OrderStatus::Draft {
        return Err(AppError::InvalidState(format!(
            "{} is a draft: edit the draft instead",
            order_code(o.number)
        )));
    }
    let on_run = store
        .on_delivery_run(principal.organization_id(), o.id)
        .await?;
    if !rules::delivery_changeable(o.status, on_run) {
        return Err(AppError::InvalidState(format!(
            "{} is {}{}: its delivery no longer changes",
            order_code(o.number),
            o.status,
            if on_run { " and on a delivery run" } else { "" }
        )));
    }
    let customer = get_customer(store, principal, o.customer_id).await?;
    let delivery = delivery_for(&customer, input.fulfilment, input.delivery_label.as_deref())
        .map_err(|e| AppError::Validation(vec![e]))?;
    let o = store
        .change_delivery(
            meta,
            id,
            &DeliveryChange {
                expected_version: input.expected_version,
                fulfilment: input.fulfilment,
                delivery,
                requested_delivery_on: input.requested_delivery_on,
            },
        )
        .await?;
    view(store, principal, o).await
}

/// Keeps a file with an order (the customer's PO, a photo of the request): PDF, PNG, JPEG or
/// WebP read from its bytes, up to 10 MiB, at most 10 per order. Needs `sales.order.create`
/// or `sales.order.confirm` at the site; any order but a cancelled one. Audited on the order.
pub async fn add_attachment<S: OrderStores>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: SalesOrderId,
    file_name: &str,
    content: &[u8],
) -> AppResult<OrderAttachment> {
    let o = load(store, principal, id).await?;
    require_writes(principal, o.site_id, "attaching a file to an order")?;
    if o.status == OrderStatus::Cancelled {
        return Err(AppError::InvalidState(format!(
            "{} is cancelled: nothing more is kept with it",
            order_code(o.number)
        )));
    }
    let file_name = rules::attachment_file_name(file_name).map_err(|e| order_field(e, ""))?;
    let content_type = rules::attachment_content_type(content).map_err(|e| order_field(e, ""))?;
    store
        .add_attachment(
            &principal.command(request_id, None),
            id,
            &NewAttachment {
                file_name,
                content_type,
                sha256: hex::encode(Sha256::digest(content)),
                content: content.to_vec(),
            },
        )
        .await
}

/// One of an order's files with its bytes, to download. Needs the order's read rights.
pub async fn attachment<S: OrderStores>(
    store: &S,
    principal: &Principal,
    id: SalesOrderId,
    attachment: SalesOrderAttachmentId,
) -> AppResult<(OrderAttachment, Vec<u8>)> {
    load(store, principal, id).await?;
    store
        .attachment_content(principal.organization_id(), id, attachment)
        .await?
        .ok_or(AppError::NotFound("attachment"))
}

/// Most events an order's history returns.
pub const MAX_ORDER_EVENTS: u32 = 500;

/// The order's audit trail in the order it was written (`audit_events.seq`): created, edited,
/// confirmed, approved, delivery changed, files attached … Needs the order's read rights.
pub async fn events<S: OrderStores>(
    store: &S,
    principal: &Principal,
    id: SalesOrderId,
) -> AppResult<Vec<OrderEvent>> {
    load(store, principal, id).await?;
    store
        .order_events(principal.organization_id(), id, MAX_ORDER_EVENTS)
        .await
}

// ---------------------------------------------------------------------------------------
// Lists
// ---------------------------------------------------------------------------------------

pub struct OrderPage {
    pub items: Vec<SalesOrderSummary>,
    pub branches: Vec<Branch>,
    pub next_before: Option<i32>,
}

async fn visible_sites<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    reads: impl Fn(&Principal, BranchId) -> bool,
) -> AppResult<(Vec<Branch>, Vec<BranchId>)> {
    let branches = store.list_branches(principal.organization_id()).await?;
    let visible: Vec<BranchId> = branches
        .iter()
        .filter(|b| reads(principal, b.id))
        .map(|b| b.id)
        .collect();
    Ok((branches, visible))
}

/// Orders sold from the sites the caller reads, newest first.
pub async fn list<S: OrderStores>(
    store: &S,
    principal: &Principal,
    mut filter: OrderFilter,
    mine: bool,
) -> AppResult<OrderPage> {
    if !(1..=200).contains(&filter.limit) {
        return Err(AppError::field("limit", "must be between 1 and 200"));
    }
    if let (Some(f), Some(t)) = (filter.from, filter.to)
        && f > t
    {
        return Err(AppError::field("to", "is before from"));
    }
    filter.text =
        rules::optional_text("q", filter.text.as_deref(), 100).map_err(|e| order_field(e, ""))?;
    let (branches, visible) = visible_sites(store, principal, reads_at).await?;
    if visible.is_empty() {
        return Err(AppError::Forbidden(
            "reading orders needs sales.order.create, sales.order.confirm, sales.order.approve_exception or pricing.override at a site".into(),
        ));
    }
    if filter.site.is_some_and(|b| !visible.contains(&b)) {
        return Err(AppError::NotFound("branch"));
    }
    if mine {
        filter.created_by = Some(principal.user_id);
    }
    filter.visible = Some(visible);
    let limit = filter.limit as usize;
    filter.limit += 1;
    let mut items = store
        .list_orders(principal.organization_id(), &filter)
        .await?;
    let next_before = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|o| o.number)
    } else {
        None
    };
    Ok(OrderPage {
        items,
        branches,
        next_before,
    })
}

/// Backordered lines at the sites where the caller confirms orders, oldest first, with what is
/// free to reserve now.
pub async fn backorders<S: OrderStores>(
    store: &S,
    principal: &Principal,
    mut filter: BackorderFilter,
) -> AppResult<Vec<BackorderRow>> {
    if !(1..=500).contains(&filter.limit) {
        return Err(AppError::field("limit", "must be between 1 and 500"));
    }
    let (_, visible) = visible_sites(store, principal, |p, b| {
        p.require_at(Permission::OrderConfirm, b).is_ok()
    })
    .await?;
    if visible.is_empty() {
        return Err(AppError::Forbidden(
            "the backorder list needs sales.order.confirm at a site".into(),
        ));
    }
    if filter.site.is_some_and(|b| !visible.contains(&b)) {
        return Err(AppError::NotFound("branch"));
    }
    filter.visible = Some(visible);
    store
        .list_backorders(principal.organization_id(), &filter)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hold_runs_out_only_while_awaiting_approval() {
        let now = OffsetDateTime::now_utc();
        let mut o = SalesOrder {
            id: SalesOrderId::new(),
            number: 1,
            customer_id: CustomerId::new(),
            site_id: BranchId::new(),
            channel: OrderChannel::Phone,
            source_reference: None,
            received_by: None,
            salesperson_id: None,
            customer_po: None,
            source_subject: None,
            fulfilment: Fulfilment::Collect,
            delivery: None,
            requested_delivery_on: None,
            note: None,
            status: OrderStatus::AwaitingApproval,
            makers: Vec::new(),
            created_by: medina_domain::shared::ids::UserId::new(),
            created_at: now,
            updated_by: medina_domain::shared::ids::UserId::new(),
            updated_at: now,
            confirmed_by: None,
            confirmed_at: None,
            customer_code: None,
            customer_name: None,
            price_level: None,
            hold_expires_at: Some(now - time::Duration::minutes(1)),
            approved_at: None,
            cancelled_by: None,
            cancelled_at: None,
            cancel_reason: None,
            version: 1,
            lines: Vec::new(),
            exceptions: Vec::new(),
        };
        assert!(hold_expired(&o, now));
        o.hold_expires_at = Some(now + time::Duration::minutes(1));
        assert!(!hold_expired(&o, now));
        o.status = OrderStatus::Confirmed;
        o.hold_expires_at = Some(now - time::Duration::minutes(1));
        assert!(!hold_expired(&o, now));
    }

    #[test]
    fn source_names_are_stored_words() {
        assert_eq!(source_text(PriceSource::Agreement), "agreement");
        assert_eq!(source_text(PriceSource::Branch), "branch");
        assert_eq!(source_text(PriceSource::Organization), "organization");
    }

    fn customer(addresses: &[(&str, bool)]) -> Customer {
        use medina_domain::sales::customers::{DocumentStyle, StatusSource};
        let now = OffsetDateTime::now_utc();
        Customer {
            id: CustomerId::new(),
            code: "CUS-00001".into(),
            name: "Example Pharmacy".into(),
            customer_type: CustomerType::Pharmacy,
            kra_pin: None,
            ppb_licence: None,
            ppb_licence_expires_on: None,
            home_branch_id: None,
            home_branch_name: None,
            price_level: medina_domain::pricing::PriceLevel::Wholesale,
            payment_terms: PaymentTerms::Cash,
            document_style: DocumentStyle::Branded,
            status: CustomerStatus::Active,
            status_reason: None,
            status_source: StatusSource::Person,
            notes: None,
            legacy_code: None,
            synthetic: false,
            contacts: Vec::new(),
            addresses: addresses
                .iter()
                .map(|(label, is_default)| crate::ports::customers::Address {
                    label: (*label).into(),
                    address: format!("{label} street"),
                    town: Some("Mombasa".into()),
                    route_id: None,
                    route_code: None,
                    route_name: None,
                    delivery_days: Vec::new(),
                    is_default: *is_default,
                })
                .collect(),
            version: 1,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn a_typed_place_is_a_known_address_or_a_new_one() {
        let c = customer(&[("Shop", false), ("Store", true)]);
        // The address as typed, in any case and spacing, or with its town: that address.
        for typed in ["shop  STREET", "Shop street, Mombasa"] {
            let known = delivery_at(&c, Fulfilment::Delivery, None, Some(typed))
                .unwrap()
                .unwrap();
            assert_eq!(known.label, "Shop");
            assert_eq!(known.town.as_deref(), Some("Mombasa"));
        }
        // Anything else is a new place, kept as typed under the next free label.
        let new = delivery_at(
            &c,
            Fulfilment::Delivery,
            Some("Store"),
            Some(" Kilifi road, gate 4 "),
        )
        .unwrap()
        .unwrap();
        assert_eq!(new.label, "Address 3");
        assert_eq!(new.address, "Kilifi road, gate 4");
        assert_eq!(new.town, None);
        // A customer with no address can still be delivered to a typed place.
        let none = customer(&[]);
        let first = delivery_at(&none, Fulfilment::Delivery, None, Some("Gate 4"))
            .unwrap()
            .unwrap();
        assert_eq!(first.label, "Address 1");
        // Blank text falls back to the label rule; collect has no place.
        assert_eq!(
            delivery_at(&c, Fulfilment::Delivery, None, Some("  "))
                .unwrap()
                .unwrap()
                .label,
            "Store"
        );
        assert_eq!(
            delivery_at(&c, Fulfilment::Collect, None, Some("Gate 4")).unwrap(),
            None
        );
        let long = "x".repeat(301);
        assert_eq!(
            delivery_at(&c, Fulfilment::Delivery, None, Some(&long))
                .unwrap_err()
                .field,
            "delivery_address"
        );
    }

    #[test]
    fn delivery_goes_to_the_named_or_default_address_and_collect_has_none() {
        let c = customer(&[("Shop", false), ("Store", true)]);
        let default = delivery_for(&c, Fulfilment::Delivery, None)
            .unwrap()
            .unwrap();
        assert_eq!(default.label, "Store");
        let named = delivery_for(&c, Fulfilment::Delivery, Some(" shop "))
            .unwrap()
            .unwrap();
        assert_eq!(named.label, "Shop");
        assert_eq!(named.address, "Shop street");
        assert_eq!(
            delivery_for(&c, Fulfilment::Delivery, Some("Clinic"))
                .unwrap_err()
                .field,
            "delivery_label"
        );
        assert_eq!(delivery_for(&c, Fulfilment::Collect, None).unwrap(), None);
        assert!(delivery_for(&c, Fulfilment::Collect, Some("Shop")).is_err());
        let none = customer(&[]);
        assert!(delivery_for(&none, Fulfilment::Delivery, None).is_err());
        assert_eq!(
            delivery_for(&none, Fulfilment::Collect, None).unwrap(),
            None
        );
    }

    #[test]
    fn the_salesperson_defaults_to_the_maker() {
        let now = OffsetDateTime::now_utc();
        let maker = medina_domain::shared::ids::UserId::new();
        let mut o = SalesOrder {
            id: SalesOrderId::new(),
            number: 1,
            customer_id: CustomerId::new(),
            site_id: BranchId::new(),
            channel: OrderChannel::Email,
            source_reference: Some("EMAIL-01862".into()),
            received_by: None,
            salesperson_id: None,
            customer_po: Some("PO-2026-084".into()),
            source_subject: Some("Stock order request".into()),
            fulfilment: Fulfilment::Collect,
            delivery: None,
            requested_delivery_on: None,
            note: None,
            status: OrderStatus::Draft,
            makers: vec![maker],
            created_by: maker,
            created_at: now,
            updated_by: maker,
            updated_at: now,
            confirmed_by: None,
            confirmed_at: None,
            customer_code: None,
            customer_name: None,
            price_level: None,
            hold_expires_at: None,
            approved_at: None,
            cancelled_by: None,
            cancelled_at: None,
            cancel_reason: None,
            version: 1,
            lines: Vec::new(),
            exceptions: Vec::new(),
        };
        assert_eq!(o.salesperson(), maker);
        let other = medina_domain::shared::ids::UserId::new();
        o.salesperson_id = Some(other);
        assert_eq!(o.salesperson(), other);
        // A stored replay from before provenance still reads.
        let mut stored = serde_json::to_value(&o).unwrap();
        for k in [
            "received_by",
            "salesperson_id",
            "customer_po",
            "source_subject",
        ] {
            stored.as_object_mut().unwrap().remove(k);
        }
        let back: SalesOrder = serde_json::from_value(stored).unwrap();
        assert_eq!(back.salesperson(), maker);
    }
}
