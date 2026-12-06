//! Pricing shapes (phase 2): governed pricing settings (ADR 0007, BD-04) and SKU costs
//! (BD-07). Every decimal is a string.

use medina_application::ports::costing::{CostChange, SkuCost};
use medina_application::ports::names::Names;
use medina_application::ports::settings::SettingProposal;
use medina_domain::costing::{CostChangeKind, round_money};
use medina_domain::settings::{
    MarkupBasis, PriceRounding, PricingInput, PricingSettings, ProposalAction, ProposalStatus,
};
use medina_domain::shared::amount::Decimal;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarkupBasisDto {
    /// Price = cost × (1 + markup).
    Markup,
    /// Price = cost ÷ (1 − margin).
    Margin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriceRoundingDto {
    /// Half up to whole shillings (KES 110.50 → 111.00).
    HalfUpWholeShilling,
    /// Half up to cents.
    HalfUpCent,
}

/// The pricing setting (BD-04). Percentages are exact decimal strings, at most 2 places.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PricingValuesDto {
    pub markup_basis: MarkupBasisDto,
    /// Least markup on weighted-average cost for a main-store → branch price, percent
    /// (0-1000). A lower price needs the approver's override with a reason.
    #[schema(example = "2")]
    pub min_markup_main_to_branch: String,
    /// Least markup on cost for a branch selling price, percent (0-1000).
    #[schema(example = "10")]
    pub min_markup_branch_selling: String,
    /// A gross margin ((price − cost) ÷ price) below this percent is flagged (0 to below 100).
    #[schema(example = "15")]
    pub margin_flag_below: String,
    pub rounding: PriceRoundingDto,
}

impl From<&PricingValuesDto> for PricingInput {
    fn from(v: &PricingValuesDto) -> Self {
        Self {
            markup_basis: match v.markup_basis {
                MarkupBasisDto::Markup => MarkupBasis::Markup,
                MarkupBasisDto::Margin => MarkupBasis::Margin,
            }
            .as_str()
            .into(),
            min_markup_main_to_branch: v.min_markup_main_to_branch.clone(),
            min_markup_branch_selling: v.min_markup_branch_selling.clone(),
            margin_flag_below: v.margin_flag_below.clone(),
            rounding: match v.rounding {
                PriceRoundingDto::HalfUpWholeShilling => PriceRounding::HalfUpWholeShilling,
                PriceRoundingDto::HalfUpCent => PriceRounding::HalfUpCent,
            }
            .as_str()
            .into(),
        }
    }
}

impl From<PricingSettings> for PricingValuesDto {
    fn from(s: PricingSettings) -> Self {
        let text = s.to_input();
        Self {
            markup_basis: match s.markup_basis {
                MarkupBasis::Markup => MarkupBasisDto::Markup,
                MarkupBasis::Margin => MarkupBasisDto::Margin,
            },
            min_markup_main_to_branch: text.min_markup_main_to_branch,
            min_markup_branch_selling: text.min_markup_branch_selling,
            margin_flag_below: text.margin_flag_below,
            rounding: match s.rounding {
                PriceRounding::HalfUpWholeShilling => PriceRoundingDto::HalfUpWholeShilling,
                PriceRounding::HalfUpCent => PriceRoundingDto::HalfUpCent,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatusDto {
    Draft,
    Submitted,
    /// In force from `effective_from` until a later approval.
    Approved,
    Rejected,
    Withdrawn,
}

impl From<ProposalStatus> for ProposalStatusDto {
    fn from(s: ProposalStatus) -> Self {
        match s {
            ProposalStatus::Draft => Self::Draft,
            ProposalStatus::Submitted => Self::Submitted,
            ProposalStatus::Approved => Self::Approved,
            ProposalStatus::Rejected => Self::Rejected,
            ProposalStatus::Withdrawn => Self::Withdrawn,
        }
    }
}

/// A step on a proposal.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStepPath {
    /// Send a draft for approval (`pricing.manage`).
    Submit,
    /// Approve a submitted proposal (`pricing.approve`), never by its drafter, an editor or
    /// its submitter. It is in force at once.
    Approve,
    /// Turn a submitted proposal down with a `comment` (`pricing.approve`), never by a maker.
    Reject,
    /// Take back a draft or submitted proposal (`pricing.manage`).
    Withdraw,
}

impl From<ProposalStepPath> for ProposalAction {
    fn from(s: ProposalStepPath) -> Self {
        match s {
            ProposalStepPath::Submit => Self::Submit,
            ProposalStepPath::Approve => Self::Approve,
            ProposalStepPath::Reject => Self::Reject,
            ProposalStepPath::Withdraw => Self::Withdraw,
        }
    }
}

/// A new pricing proposal.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PricingProposalRequest {
    pub value: PricingValuesDto,
    /// Why, 1-1000 characters (required).
    #[schema(example = "Opening values agreed with the director (BD-04)")]
    pub comment: String,
}

/// Changes to a draft. Absent fields stay.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PricingProposalPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    pub value: Option<PricingValuesDto>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposalStepRequest {
    /// Required to reject; optional otherwise. 1-1000 characters.
    pub comment: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PricingProposalDto {
    pub id: Uuid,
    /// Per organization and key, from 1.
    pub number: i32,
    pub status: ProposalStatusDto,
    pub value: PricingValuesDto,
    /// Why the change was proposed.
    pub comment: String,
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
    /// Who approved, rejected or withdrew it.
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    /// Approved: in force from this moment until a later approval.
    #[serde(with = "time::serde::rfc3339::option")]
    pub effective_from: Option<OffsetDateTime>,
    /// The version in force when this one was approved.
    pub replaces_id: Option<Uuid>,
    /// Send back as `expected_version` when editing a draft.
    pub version: i32,
}

impl PricingProposalDto {
    /// `settings` is the proposal's value as read (`settings::pricing_of`).
    pub fn named(p: SettingProposal, settings: PricingSettings, names: &Names) -> Self {
        Self {
            id: p.id.as_uuid(),
            number: p.number,
            status: p.status.into(),
            value: settings.into(),
            comment: p.comment,
            created_by: p.created_by.as_uuid(),
            created_by_name: names.user(p.created_by),
            created_at: p.created_at,
            updated_by: p.updated_by.as_uuid(),
            updated_by_name: names.user(p.updated_by),
            updated_at: p.updated_at,
            submitted_by: p.submitted_by.map(|u| u.as_uuid()),
            submitted_by_name: names.user_opt(p.submitted_by),
            submitted_at: p.submitted_at,
            decided_by: p.decided_by.map(|u| u.as_uuid()),
            decided_by_name: names.user_opt(p.decided_by),
            decided_at: p.decided_at,
            decision_comment: p.decision_comment,
            effective_from: p.effective_from,
            replaces_id: p.replaces_id.map(|r| r.as_uuid()),
            version: p.version,
        }
    }
}

/// The pricing setting in force and the change under way.
#[derive(Debug, Serialize, ToSchema)]
pub struct PricingSettingsDto {
    /// The approved version in force; `null` until one is approved, and quoting refuses to
    /// run until then (BD-04).
    pub effective: Option<PricingProposalDto>,
    /// The draft or submitted proposal, if any (at most one at a time).
    pub pending: Vec<PricingProposalDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PricingProposalPage {
    /// Newest first: every proposal, whatever became of it.
    pub items: Vec<PricingProposalDto>,
    pub next_before: Option<Uuid>,
}

/// A decimal rounded to cents, for showing.
fn cents(d: Decimal) -> String {
    format!("{:.2}", round_money(d))
}

/// A SKU's cost in the organization's one pool (BD-07).
#[derive(Debug, Serialize, ToSchema)]
pub struct SkuCostDto {
    pub sku_id: Uuid,
    /// Moving weighted-average landed cost per base unit, KES excluding VAT, 6 places;
    /// `null` until a costed goods receipt posts.
    #[schema(example = "41.666667")]
    pub average_cost: Option<String>,
    /// The same, rounded half up to cents, for showing.
    #[schema(example = "41.67")]
    pub average_cost_display: Option<String>,
    /// The latest goods receipt still standing: its landed cost per base unit, 6 places. A
    /// reference for price reviews, never the valuation.
    pub last_receipt_cost: Option<String>,
    pub last_goods_receipt_id: Option<Uuid>,
    pub last_goods_receipt_number: Option<i64>,
    pub last_received_on: Option<String>,
    /// Base units held by the organization, every bucket and site.
    pub on_hand: i64,
    /// `on_hand × average_cost`, KES, rounded to cents; `null` without an average.
    pub stock_value: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
    /// How many times the average moved.
    pub version: i32,
}

impl SkuCostDto {
    /// A SKU with no cost row: nothing received yet.
    pub fn none(sku_id: Uuid) -> Self {
        Self {
            sku_id,
            average_cost: None,
            average_cost_display: None,
            last_receipt_cost: None,
            last_goods_receipt_id: None,
            last_goods_receipt_number: None,
            last_received_on: None,
            on_hand: 0,
            stock_value: None,
            updated_at: None,
            version: 0,
        }
    }
}

impl From<SkuCost> for SkuCostDto {
    fn from(c: SkuCost) -> Self {
        Self {
            sku_id: c.sku_id.as_uuid(),
            average_cost: c.average_cost.map(|a| format!("{a:.6}")),
            average_cost_display: c.average_cost.map(cents),
            last_receipt_cost: c.last_receipt_cost.map(|a| format!("{a:.6}")),
            last_goods_receipt_id: c.last_goods_receipt_id.map(|g| g.as_uuid()),
            last_goods_receipt_number: c.last_goods_receipt_number,
            last_received_on: c.last_received_on.map(|d| d.to_string()),
            on_hand: c.on_hand,
            stock_value: c
                .average_cost
                .and_then(|a| a.checked_mul(Decimal::from(c.on_hand)))
                .map(cents),
            updated_at: c.updated_at,
            version: c.version,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CostChangeKindDto {
    /// A goods receipt posted.
    Receipt,
    /// A goods receipt's posting was reversed.
    ReceiptReversal,
}

impl From<CostChangeKind> for CostChangeKindDto {
    fn from(k: CostChangeKind) -> Self {
        match k {
            CostChangeKind::Receipt => Self::Receipt,
            CostChangeKind::ReceiptReversal => Self::ReceiptReversal,
        }
    }
}

/// One move of a SKU's average.
#[derive(Debug, Serialize, ToSchema)]
pub struct CostChangeDto {
    pub id: Uuid,
    pub kind: CostChangeKindDto,
    pub goods_receipt_id: Uuid,
    pub goods_receipt_number: i64,
    /// The receipt's ledger posting, or the reversal's.
    pub posting_id: Uuid,
    /// The organization's base units just before the change.
    pub on_hand_before: i64,
    /// Base units in, or out (negative) for a reversal.
    pub quantity: i64,
    /// Landed value in or out, KES, signed like `quantity`, 6 places.
    pub value: String,
    /// Per base unit, 6 places: the receipt's landed cost, or what the reversal took out.
    pub unit_cost: String,
    pub average_before: Option<String>,
    pub average_after: String,
    pub changed_by: Uuid,
    pub changed_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub changed_at: OffsetDateTime,
}

impl CostChangeDto {
    pub fn named(c: CostChange, names: &Names) -> Self {
        Self {
            id: c.id.as_uuid(),
            kind: c.kind.into(),
            goods_receipt_id: c.goods_receipt_id.as_uuid(),
            goods_receipt_number: c.goods_receipt_number,
            posting_id: c.posting_id.as_uuid(),
            on_hand_before: c.on_hand_before,
            quantity: c.quantity,
            value: format!("{:.6}", c.value),
            unit_cost: format!("{:.6}", c.unit_cost),
            average_before: c.average_before.map(|a| format!("{a:.6}")),
            average_after: format!("{:.6}", c.average_after),
            changed_by_name: names.user(c.changed_by),
            changed_by: c.changed_by.as_uuid(),
            changed_at: c.changed_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CostChangePage {
    /// Newest first.
    pub items: Vec<CostChangeDto>,
    pub next_before: Option<Uuid>,
}
