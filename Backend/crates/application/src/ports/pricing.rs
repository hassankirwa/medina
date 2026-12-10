//! Selling prices and price change requests (BD-04, BD-42). Prices move only by approving a
//! change request, in the approval's transaction.

use medina_domain::catalogue::lifecycle::CatalogueStatus;
use medina_domain::catalogue::naming::StockCode;
use medina_domain::pricing::PriceLevel;
use medina_domain::settings::{ProposalAction, ProposalStatus};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, OrganizationId, PriceChangeId, PriceListId, ProductId, SettingProposalId,
    SkuId, SkuPriceId, SkuUomId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::CommandMeta;
use crate::error::AppResult;

/// A SKU as the price screens name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PricedSku {
    pub id: SkuId,
    pub status: CatalogueStatus,
    pub stock_code: StockCode,
    pub display_label: String,
    pub base_unit: String,
    pub product_id: ProductId,
    pub product_label: String,
}

/// A unit the SKU is sold in: an approved unit version with `can_sell`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaleUnit {
    pub unit_code: String,
    pub unit_name: String,
    pub sku_uom_id: SkuUomId,
    /// Base units in one of this unit.
    pub base_quantity: i64,
}

/// A price of the organization's list or a branch's own list, in force from
/// `effective_from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkuPrice {
    pub id: SkuPriceId,
    /// The branch whose own list it is on; `None` for the organization list.
    pub branch_id: Option<BranchId>,
    pub level: PriceLevel,
    pub unit_code: String,
    pub base_quantity: i64,
    pub price: Decimal,
    pub effective_from: Date,
    pub price_change_id: PriceChangeId,
    pub price_change_number: i32,
    pub approved_by: UserId,
    pub approved_at: OffsetDateTime,
    /// The agreement (AG-0003 → 3) whose price it is; `None` on the organization's or a
    /// branch's list.
    pub agreement_number: Option<i32>,
}

/// A price in force on one list, with its SKU, for the price lists screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedPrice {
    pub sku_id: SkuId,
    pub product_id: ProductId,
    pub stock_code: StockCode,
    pub sku_label: String,
    pub product_label: String,
    /// Weighted-average cost per base unit (BD-07); `None` before the first costed receipt.
    pub average_cost: Option<Decimal>,
    /// `None` for the organization list.
    pub branch_id: Option<BranchId>,
    pub unit_code: String,
    pub base_quantity: i64,
    pub price: Decimal,
    pub effective_from: Date,
    pub price_change_number: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkuPricePage {
    pub items: Vec<SkuPrice>,
    pub next_before: Option<SkuPriceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceChangeLine {
    pub line_no: i32,
    pub sku_id: SkuId,
    pub level: PriceLevel,
    pub unit_code: String,
    pub sku_uom_id: SkuUomId,
    pub base_quantity: i64,
    #[serde(with = "crate::ports::decimal_text")]
    pub requested_price: Decimal,
    /// Rounded by the pricing setting: what takes effect.
    #[serde(with = "crate::ports::decimal_text")]
    pub price: Decimal,
    /// Set at approval.
    #[serde(with = "crate::ports::decimal_text::option")]
    pub minimum_price: Option<Decimal>,
    pub below_minimum: Option<bool>,
    /// The SKU's weighted-average cost checked against at approval.
    #[serde(default, with = "crate::ports::decimal_text::option")]
    pub average_cost: Option<Decimal>,
}

/// The customer price agreement a change request is on (BD-52).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgreementRef {
    /// The agreement's price list.
    pub id: PriceListId,
    /// AG-0003 → 3.
    pub number: i32,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    /// The site that sells under it (any site, the main warehouse included).
    pub branch_id: BranchId,
    pub valid_from: Date,
    pub valid_to: Date,
}

/// A request to change prices on one list from an effective date: one SKU's, made from
/// its page, or many SKUs' from an imported file (`sku_id` is then `None`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceChange {
    pub id: PriceChangeId,
    pub number: i32,
    pub price_list_id: PriceListId,
    /// The branch whose own list it changes; `None` for the organization list (BD-44).
    #[serde(default)]
    pub branch_id: Option<BranchId>,
    /// The one SKU it changes; `None` for a multi-product request (each line names its SKU).
    pub sku_id: Option<SkuId>,
    pub status: ProposalStatus,
    pub effective_from: Date,
    pub reason: String,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub decided_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    /// The pricing setting version the approval checked against.
    pub settings_proposal_id: Option<SettingProposalId>,
    #[serde(with = "crate::ports::decimal_text::option")]
    pub average_cost_at_decision: Option<Decimal>,
    pub below_minimum_overridden: bool,
    pub version: i32,
    pub lines: Vec<PriceChangeLine>,
    /// The customer agreement it prices; `None` for the organization's or a branch's list.
    #[serde(default)]
    pub agreement: Option<AgreementRef>,
}

/// A line to write: the unit already matched to the SKU's approved sale unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPriceLine {
    pub sku: SkuId,
    pub level: PriceLevel,
    pub unit_code: String,
    pub sku_uom_id: SkuUomId,
    pub base_quantity: i64,
    pub requested_price: Decimal,
    pub price: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPriceChange {
    /// `None` for a multi-product request.
    pub sku: Option<SkuId>,
    /// A branch's own list, made on first use; `None` for the organization list.
    pub branch: Option<BranchId>,
    /// An existing customer agreement's list (an amendment); `branch` is then `None`.
    pub agreement: Option<PriceListId>,
    pub effective_from: Date,
    pub reason: String,
    pub lines: Vec<NewPriceLine>,
}

/// A new customer agreement and its first request, written together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAgreement {
    pub customer: CustomerId,
    pub branch: BranchId,
    pub valid_from: Date,
    pub valid_to: Date,
    /// Effective from `valid_from`; `branch` and `agreement` are `None`.
    pub change: NewPriceChange,
}

/// A customer price agreement as stored, with what its status is derived from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agreement {
    pub reference: AgreementRef,
    pub customer_level: PriceLevel,
    pub created_by: UserId,
    pub created_at: OffsetDateTime,
    /// The latest change to it (a request made, edited or decided).
    pub updated_at: OffsetDateTime,
    /// SKU and unit pairs it has ever priced (approved).
    pub priced_lines: i64,
    /// The open request (draft or submitted), if any: id, number, status, line count.
    pub open_change: Option<(PriceChangeId, i32, ProposalStatus, i64)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgreementFilter {
    pub customer: Option<CustomerId>,
    pub branch: Option<BranchId>,
    /// Only agreements selling at these sites (`None`: every site).
    pub sites: Option<Vec<BranchId>>,
    /// Only agreements ending on or before this day.
    pub ends_by: Option<Date>,
    /// Only agreements that ended before this day.
    pub ended_before: Option<Date>,
}

/// Where a customer's price comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceSource {
    Agreement,
    Branch,
    Organization,
}

/// The price a customer pays for one sale unit at a site on a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerPrice {
    pub source: PriceSource,
    pub price: SkuPrice,
    /// For an agreement price, the agreement's list.
    pub agreement_list: Option<PriceListId>,
}

/// Changes to a draft; `None` keeps a field. New lines replace them all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceChangeEdit {
    pub effective_from: Option<Date>,
    pub reason: Option<String>,
    pub lines: Option<Vec<NewPriceLine>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceChangeStep {
    pub action: ProposalAction,
    pub comment: Option<String>,
    /// Approve a price under the minimum markup, or without a cost to check against.
    pub override_below_minimum: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceChangeFilter {
    pub status: Option<ProposalStatus>,
    pub sku: Option<SkuId>,
    /// Only changes to this branch's own list.
    pub branch: Option<BranchId>,
    /// Only changes to this customer agreement.
    pub agreement: Option<PriceListId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceChangePage {
    pub items: Vec<PriceChange>,
    pub next_before: Option<PriceChangeId>,
}

pub trait PriceStore: Send + Sync {
    /// `None` outside the organization.
    fn priced_sku(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> impl Future<Output = AppResult<Option<PricedSku>>> + Send;

    /// The organization's SKUs with these stock codes, any status; codes it lacks are left
    /// out.
    fn skus_by_stock_code(
        &self,
        organization: OrganizationId,
        codes: &[StockCode],
    ) -> impl Future<Output = AppResult<Vec<PricedSku>>> + Send;

    /// The SKU's approved units with `can_sell`, smallest first.
    fn sale_units(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> impl Future<Output = AppResult<Vec<SaleUnit>>> + Send;

    /// Today at `branch` (its own timezone), or without one at the main warehouse.
    fn local_date(
        &self,
        organization: OrganizationId,
        branch: Option<BranchId>,
    ) -> impl Future<Output = AppResult<Date>> + Send;

    /// The latest local date over the organization's active branches: a price effective from
    /// it is not in the past anywhere.
    fn latest_local_date(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Date>> + Send;

    /// The price in force on `day` per level and unit, and those approved to start later.
    /// Without a branch, the organization list; with one, the branch's own price where it
    /// has one and the organization price otherwise (BD-44).
    fn prices(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        day: Date,
        branch: Option<BranchId>,
    ) -> impl Future<Output = AppResult<(Vec<SkuPrice>, Vec<SkuPrice>)>> + Send;

    /// Every price in force on `day` at `level`, on every list, with its SKU and the SKU's
    /// average cost: the rows the price lists screen is built from. Approved SKUs only.
    fn listed_prices(
        &self,
        organization: OrganizationId,
        level: PriceLevel,
        day: Date,
    ) -> impl Future<Output = AppResult<Vec<ListedPrice>>> + Send;

    /// Every price of one list (the organization's, or `branch`'s own), latest effective
    /// date first.
    #[allow(clippy::too_many_arguments)]
    fn price_history(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        branch: Option<BranchId>,
        level: Option<PriceLevel>,
        unit_code: Option<&str>,
        before: Option<SkuPriceId>,
        limit: u32,
    ) -> impl Future<Output = AppResult<SkuPricePage>> + Send;

    fn create_change(
        &self,
        meta: &CommandMeta,
        new: &NewPriceChange,
    ) -> impl Future<Output = AppResult<PriceChange>> + Send;

    /// Only a draft, at `expected_version`.
    fn update_change(
        &self,
        meta: &CommandMeta,
        id: PriceChangeId,
        expected_version: i32,
        edit: &PriceChangeEdit,
    ) -> impl Future<Output = AppResult<PriceChange>> + Send;

    /// Under a lock, at `expected_version`. A decision by anyone who drafted, edited or
    /// submitted it is `SELF_APPROVAL`. Approving checks every price against the approved
    /// pricing setting and the cost at that moment, and puts the prices on the list.
    fn step_change(
        &self,
        meta: &CommandMeta,
        id: PriceChangeId,
        expected_version: i32,
        step: &PriceChangeStep,
    ) -> impl Future<Output = AppResult<PriceChange>> + Send;

    fn get_change(
        &self,
        organization: OrganizationId,
        id: PriceChangeId,
    ) -> impl Future<Output = AppResult<Option<PriceChange>>> + Send;

    /// Numbers the agreement (AG-0001 per organization), makes its list and drafts its first
    /// request in one transaction. An agreement of the same customer at the same site whose
    /// period overlaps (and that is live: priced, or with a request open) is
    /// `AGREEMENT_OVERLAPS`.
    fn create_agreement(
        &self,
        meta: &CommandMeta,
        new: &NewAgreement,
    ) -> impl Future<Output = AppResult<PriceChange>> + Send;

    fn get_agreement(
        &self,
        organization: OrganizationId,
        id: PriceListId,
    ) -> impl Future<Output = AppResult<Option<Agreement>>> + Send;

    /// Newest number first.
    fn list_agreements(
        &self,
        organization: OrganizationId,
        filter: &AgreementFilter,
    ) -> impl Future<Output = AppResult<Vec<Agreement>>> + Send;

    /// The agreement's prices in force on `day` (latest approved row effective on or before
    /// it), one per SKU and unit, whatever the level; with the SKU each prices.
    fn agreement_prices(
        &self,
        organization: OrganizationId,
        agreement: PriceListId,
        day: Date,
    ) -> impl Future<Output = AppResult<Vec<(SkuId, SkuPrice)>>> + Send;

    /// What `customer` pays for `sku` at `branch` on `day`, one row per unit that has a
    /// price: their agreement at that site (in its period), else the site's own list at
    /// `level`, else the organization list at `level`. One query.
    #[allow(clippy::too_many_arguments)]
    fn customer_prices(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        level: PriceLevel,
        branch: BranchId,
        sku: SkuId,
        day: Date,
    ) -> impl Future<Output = AppResult<Vec<CustomerPrice>>> + Send;

    /// Newest first.
    fn list_changes(
        &self,
        organization: OrganizationId,
        filter: &PriceChangeFilter,
        before: Option<PriceChangeId>,
        limit: u32,
    ) -> impl Future<Output = AppResult<PriceChangePage>> + Send;
}
