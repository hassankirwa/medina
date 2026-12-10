//! Customer price agreements (BD-47, BD-52) and what a customer pays. Amounts are strings:
//! prices in KES excluding VAT with 2 places.

use medina_application::ports::names::Names;
use medina_application::ports::pricing::{PriceSource, SaleUnit};
use medina_application::price_agreements::{
    AgreementLine, AgreementStatus, AgreementSummary, AgreementView, CustomerPrices, PendingLine,
};
use medina_domain::shared::amount::Decimal;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::prices::{
    PriceFiguresDto, PriceLevelDto, PriceSiteDto, PriceSourceDto, agreement_code,
};

fn money(d: Decimal) -> String {
    format!("{d:.2}")
}

/// Where an agreement stands today at its site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgreementStatusDto {
    /// Never approved; its first request is a draft.
    Draft,
    /// Never approved; its first request is submitted.
    AwaitingApproval,
    /// Approved; the period has not started.
    Scheduled,
    Active,
    Expired,
    /// Its every request was rejected or withdrawn; it holds no prices and blocks no period.
    NotApproved,
}

impl From<AgreementStatus> for AgreementStatusDto {
    fn from(s: AgreementStatus) -> Self {
        match s {
            AgreementStatus::Draft => Self::Draft,
            AgreementStatus::AwaitingApproval => Self::AwaitingApproval,
            AgreementStatus::Scheduled => Self::Scheduled,
            AgreementStatus::Active => Self::Active,
            AgreementStatus::Expired => Self::Expired,
            AgreementStatus::NotApproved => Self::NotApproved,
        }
    }
}

impl From<AgreementStatusDto> for AgreementStatus {
    fn from(s: AgreementStatusDto) -> Self {
        match s {
            AgreementStatusDto::Draft => Self::Draft,
            AgreementStatusDto::AwaitingApproval => Self::AwaitingApproval,
            AgreementStatusDto::Scheduled => Self::Scheduled,
            AgreementStatusDto::Active => Self::Active,
            AgreementStatusDto::Expired => Self::Expired,
            AgreementStatusDto::NotApproved => Self::NotApproved,
        }
    }
}

/// An agreement in a list.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceAgreementSummaryDto {
    pub id: Uuid,
    #[schema(example = "AG-0003")]
    pub number: String,
    pub customer_id: Uuid,
    #[schema(example = "CUS-00118")]
    pub customer_code: String,
    pub customer_name: String,
    /// The customer's price level now (agreement prices apply whatever it is).
    pub customer_level: PriceLevelDto,
    /// The selling site; the main warehouse may sell under an agreement too.
    pub branch: PriceSiteDto,
    /// SKU and unit pairs it prices; before its first approval, those its request proposes.
    pub line_count: i64,
    pub valid_from: String,
    pub valid_to: String,
    pub status: AgreementStatusDto,
    /// Today at its site: what `status` is read on.
    pub as_of: String,
    /// An approved agreement with a request open (an amendment awaiting a decision).
    pub open_amendment: bool,
    /// The open request (the first one, or an amendment), if any.
    pub open_change_id: Option<Uuid>,
    pub open_change_number: Option<i32>,
    pub created_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Its latest change: a request made, edited or decided.
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl From<AgreementSummary> for PriceAgreementSummaryDto {
    fn from(s: AgreementSummary) -> Self {
        let a = s.agreement;
        let r = a.reference;
        Self {
            id: r.id.as_uuid(),
            number: agreement_code(r.number),
            customer_id: r.customer_id.as_uuid(),
            customer_code: r.customer_code,
            customer_name: r.customer_name,
            customer_level: a.customer_level.into(),
            branch: (&s.branch).into(),
            line_count: s.line_count,
            valid_from: r.valid_from.to_string(),
            valid_to: r.valid_to.to_string(),
            status: s.status.into(),
            as_of: s.today.to_string(),
            open_amendment: s.open_amendment,
            open_change_id: a.open_change.map(|c| c.0.as_uuid()),
            open_change_number: a.open_change.map(|c| c.1),
            created_by: a.created_by.as_uuid(),
            created_at: a.created_at,
            updated_at: a.updated_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PriceAgreementList {
    /// Newest number first (at most 500).
    pub items: Vec<PriceAgreementSummaryDto>,
}

/// A SKU a line prices.
#[derive(Debug, Serialize, ToSchema)]
pub struct AgreementSkuDto {
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub product_id: Uuid,
    pub product_label: String,
}

impl From<&medina_application::ports::pricing::PricedSku> for AgreementSkuDto {
    fn from(s: &medina_application::ports::pricing::PricedSku) -> Self {
        Self {
            sku_id: s.id.as_uuid(),
            stock_code: s.stock_code.to_string(),
            sku_label: s.display_label.clone(),
            product_id: s.product_id.as_uuid(),
            product_label: s.product_label.clone(),
        }
    }
}

/// An agreed price in force, against the site's list price.
#[derive(Debug, Serialize, ToSchema)]
pub struct AgreementLineDto {
    pub sku: AgreementSkuDto,
    #[schema(example = "box")]
    pub unit_code: String,
    pub base_quantity: i64,
    /// What the customer pays under the agreement.
    #[schema(example = "300.00")]
    pub agreed_price: String,
    pub effective_from: String,
    pub price_change_id: Uuid,
    pub price_change_number: i32,
    /// What they would pay without it: the site's price at the customer's level (its own
    /// list, else the organization's); null when none.
    pub list_price: Option<String>,
    pub list_source: Option<PriceSourceDto>,
    /// Against the site's cost: minimum, margin and `below_minimum`. Null without
    /// `pricing.manage` or `pricing.approve` (BD-43).
    pub figures: Option<PriceFiguresDto>,
}

impl From<AgreementLine> for AgreementLineDto {
    fn from(l: AgreementLine) -> Self {
        Self {
            sku: (&l.sku).into(),
            unit_code: l.price.unit_code.clone(),
            base_quantity: l.price.base_quantity,
            agreed_price: money(l.price.price),
            effective_from: l.price.effective_from.to_string(),
            price_change_id: l.price.price_change_id.as_uuid(),
            price_change_number: l.price.price_change_number,
            list_price: l.list_price.as_ref().map(|p| money(p.price)),
            list_source: l.list_price.as_ref().map(crate::dto::prices::price_source),
            figures: l.figures.map(Into::into),
        }
    }
}

/// A price the open request proposes.
#[derive(Debug, Serialize, ToSchema)]
pub struct AgreementPendingLineDto {
    pub sku: AgreementSkuDto,
    pub unit_code: String,
    pub base_quantity: i64,
    pub proposed_price: String,
    pub list_price: Option<String>,
    pub figures: Option<PriceFiguresDto>,
}

impl From<PendingLine> for AgreementPendingLineDto {
    fn from(l: PendingLine) -> Self {
        Self {
            sku: (&l.sku).into(),
            unit_code: l.line.unit_code,
            base_quantity: l.line.base_quantity,
            proposed_price: money(l.line.price),
            list_price: l.list_price.as_ref().map(|p| money(p.price)),
            figures: l.figures.map(Into::into),
        }
    }
}

/// A request made on the agreement.
#[derive(Debug, Serialize, ToSchema)]
pub struct AgreementChangeDto {
    pub id: Uuid,
    /// PCR number.
    pub number: i32,
    pub status: crate::dto::pricing::ProposalStatusDto,
    pub effective_from: String,
    pub reason: String,
    pub line_count: usize,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub below_minimum_overridden: bool,
}

/// One agreement: the prices in force and what is proposed.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceAgreementDto {
    #[serde(flatten)]
    pub summary: PriceAgreementSummaryDto,
    /// The day `lines` are read on: today, kept within the period.
    pub prices_as_of: String,
    pub lines: Vec<AgreementLineDto>,
    /// The open request's lines; empty without one, or without `pricing.manage` or
    /// `pricing.approve`.
    pub pending_lines: Vec<AgreementPendingLineDto>,
    /// Every request on it, newest first (up to 50); empty for a quoter.
    pub changes: Vec<AgreementChangeDto>,
}

impl PriceAgreementDto {
    pub fn new(v: AgreementView, names: &Names) -> Self {
        Self {
            prices_as_of: v.as_of.to_string(),
            lines: v.lines.into_iter().map(Into::into).collect(),
            pending_lines: v.pending.into_iter().map(Into::into).collect(),
            changes: v
                .changes
                .into_iter()
                .map(|c| AgreementChangeDto {
                    id: c.id.as_uuid(),
                    number: c.number,
                    status: c.status.into(),
                    effective_from: c.effective_from.to_string(),
                    line_count: c.lines.len(),
                    created_by_name: names.user(c.created_by),
                    created_at: c.created_at,
                    decided_by_name: names.user_opt(c.decided_by),
                    decided_at: c.decided_at,
                    below_minimum_overridden: c.below_minimum_overridden,
                    reason: c.reason,
                })
                .collect(),
            summary: v.summary.into(),
        }
    }
}

/// One agreed price.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgreementLineRequest {
    pub sku_id: Uuid,
    /// A unit the SKU is sold in.
    #[schema(example = "box")]
    pub unit_code: String,
    /// KES excluding VAT, at most 2 places; rounded by the approved setting.
    #[schema(example = "300.00")]
    pub price: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PriceAgreementRequest {
    pub customer_id: Uuid,
    /// The selling site: any active site, the main warehouse included.
    pub branch_id: Uuid,
    /// `YYYY-MM-DD`, today or later (at most 366 days ahead); the first request takes effect
    /// on it.
    #[schema(example = "2026-12-01")]
    pub valid_from: String,
    /// `YYYY-MM-DD`, on or after `valid_from`; the agreement's prices stop applying after it.
    #[schema(example = "2027-03-31")]
    pub valid_to: String,
    /// Why, 1-1000 characters.
    pub reason: String,
    /// 1-5000 prices, one per SKU and unit.
    pub lines: Vec<AgreementLineRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PriceAgreementAmendment {
    /// `YYYY-MM-DD`, today or later and within the agreement's period.
    pub effective_from: String,
    pub reason: String,
    /// New or changed prices; the agreement's other prices stay.
    pub lines: Vec<AgreementLineRequest>,
}

/// What the customer pays for one sale unit.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerUnitPriceDto {
    pub unit_code: String,
    pub unit_name: String,
    pub base_quantity: i64,
    /// KES excluding VAT; null when no list prices the unit at the customer's level.
    pub price: Option<String>,
    pub source: Option<PriceSourceDto>,
    /// `AG-0003`, `Mombasa branch list` or `Organization list`.
    pub source_label: Option<String>,
    /// The agreement's id, for an agreement price.
    pub agreement_id: Option<Uuid>,
    pub effective_from: Option<String>,
    /// The approved request that set the price (PCR number).
    pub price_change_number: Option<i32>,
}

/// What a customer pays for a SKU at a site on a day: their agreement price there, else the
/// site's own list at their level, else the organization's.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerPricesDto {
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    /// Walk-in customers are retail.
    pub price_level: PriceLevelDto,
    pub branch: PriceSiteDto,
    pub sku: AgreementSkuDto,
    pub date: String,
    /// Every unit the SKU is sold in.
    pub units: Vec<CustomerUnitPriceDto>,
}

impl From<CustomerPrices> for CustomerPricesDto {
    fn from(c: CustomerPrices) -> Self {
        let branch_label = format!("{} list", c.branch.name);
        Self {
            customer_id: c.customer.id.as_uuid(),
            customer_code: c.customer.code.to_string(),
            customer_name: c.customer.name.to_string(),
            price_level: c.customer.price_level.into(),
            branch: (&c.branch).into(),
            sku: (&c.sku).into(),
            date: c.day.to_string(),
            units: c
                .units
                .into_iter()
                .map(|(u, p): (SaleUnit, _)| {
                    let p: Option<medina_application::ports::pricing::CustomerPrice> = p;
                    CustomerUnitPriceDto {
                        unit_code: u.unit_code,
                        unit_name: u.unit_name,
                        base_quantity: u.base_quantity,
                        price: p.as_ref().map(|p| money(p.price.price)),
                        source: p.as_ref().map(|p| match p.source {
                            PriceSource::Agreement => PriceSourceDto::Agreement,
                            PriceSource::Branch => PriceSourceDto::Branch,
                            PriceSource::Organization => PriceSourceDto::Organization,
                        }),
                        source_label: p.as_ref().map(|p| match p.source {
                            PriceSource::Agreement => {
                                agreement_code(p.price.agreement_number.unwrap_or_default())
                            }
                            PriceSource::Branch => branch_label.clone(),
                            PriceSource::Organization => "Organization list".to_owned(),
                        }),
                        agreement_id: p
                            .as_ref()
                            .and_then(|p| p.agreement_list)
                            .map(|l| l.as_uuid()),
                        effective_from: p.as_ref().map(|p| p.price.effective_from.to_string()),
                        price_change_number: p.as_ref().map(|p| p.price.price_change_number),
                    }
                })
                .collect(),
        }
    }
}
