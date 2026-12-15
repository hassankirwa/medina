//! Catalogue search response shapes (increment 2c, reduced).

use std::collections::BTreeMap;

use medina_application::ports::inventory::SkuStock;
use medina_application::ports::search::{MatchTier, MatchedOn, SearchHit, SearchResults, SkuHit};
use medina_domain::shared::ids::SkuId;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use super::catalogue::{
    dosage_form_schema, product_kind_schema, release_type_schema, route_schema,
};

/// How strongly a product matched, best first; results come in this order.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchTierDto {
    /// The query is an ATC code or group (`J01`, `J01CA04`) holding the product's code.
    AtcCode,
    /// A name equals the query (case, spaces and punctuation aside).
    Exact,
    /// A name starts with the query; a number is never cut ("500" does not start "5000").
    Prefix,
    /// Every word of the query starts a word of the product's names, in any order.
    Words,
}

/// Which text matched.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchedOnDto {
    AtcCode,
    /// The catalogue label.
    Name,
    /// The wording the product came with (an imported list's product name).
    SourceLabel,
    Brand,
    /// An active ingredient.
    Generic,
    /// Several names, word by word.
    Words,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SearchSkuDto {
    pub id: Uuid,
    #[schema(example = "SKU-000123")]
    pub stock_code: String,
    pub display_label: String,
    pub base_unit: String,
    /// Stock at the `branch_id` searched for, in `base_unit`; null when no branch was given.
    pub stock: Option<SkuStockDto>,
}

/// One SKU's stock at the branch searched for, in its base unit.
#[derive(Debug, Serialize, ToSchema)]
pub struct SkuStockDto {
    /// Can be sold now: `available` stock of batches not expired at the branch's date.
    pub available: i64,
    /// Everything on hand, in any bucket (quarantine, damaged, expired included).
    pub on_hand: i64,
    /// Of `available`, held by reservations for orders (ADR 0015).
    pub reserved: i64,
    /// What can still be promised: `available - reserved` ("Available to sell").
    pub available_to_promise: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SearchHitDto {
    pub product_id: Uuid,
    #[schema(schema_with = product_kind_schema)]
    pub kind: String,
    #[schema(example = "Amoxil (Amoxicillin 500 mg capsule)")]
    pub display_label: String,
    /// The wording the product came with, verbatim.
    pub original_label: Option<String>,
    #[schema(example = "J01CA04")]
    pub atc_code: Option<String>,
    /// `null` while the manufacturer is not verified; screens should say so.
    pub manufacturer_name: Option<String>,
    pub manufacturer_verified: bool,
    pub brand_name: Option<String>,
    /// Active ingredients, alphabetically; empty for devices and other goods.
    pub generic_names: Vec<String>,
    #[schema(schema_with = dosage_form_schema)]
    pub dosage_form: Option<String>,
    #[schema(schema_with = route_schema)]
    pub route: Option<String>,
    #[schema(schema_with = release_type_schema)]
    pub release_type: Option<String>,
    /// The active ingredients' strengths as printed, in ingredient name order (`500 mg`,
    /// `500 mg + 125 mg`, `250 mg/5 mL`); null for devices and other goods.
    #[schema(example = "500 mg")]
    pub strength: Option<String>,
    /// Set on an alternative (asked for with `alternatives=true`): the matched product with
    /// the same active ingredients at the same strengths. Null on a match ("exact brand").
    pub alternative_of: Option<Uuid>,
    /// Approved SKUs by stock code. Empty until one is added: products imported from a
    /// list have none yet.
    pub skus: Vec<SearchSkuDto>,
    /// Sum of the SKUs' `available` at the branch searched for; null without a branch.
    pub available: Option<i64>,
    /// Sum of the SKUs' `available_to_promise`; null without a branch.
    pub available_to_promise: Option<i64>,
    pub tier: MatchTierDto,
    pub matched_on: MatchedOnDto,
}

/// Search results. With `branch_id`, each SKU carries its stock at that branch; without,
/// stock is null (never shown as zero).
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResultsDto {
    /// The branch whose stock is shown, if one was asked for.
    pub branch_id: Option<Uuid>,
    pub items: Vec<SearchHitDto>,
    /// More products matched than `limit`: narrow the query.
    pub truncated: bool,
}

/// Stock per SKU at the branch searched for.
pub type StockBySku = BTreeMap<SkuId, SkuStock>;

impl SearchSkuDto {
    fn new(s: SkuHit, stock: Option<&StockBySku>) -> Self {
        Self {
            stock: stock.map(|by_sku| {
                let found = by_sku.get(&s.id).copied().unwrap_or_default();
                SkuStockDto {
                    available: found.available,
                    on_hand: found.on_hand,
                    reserved: found.reserved,
                    available_to_promise: found.available_to_promise(),
                }
            }),
            id: s.id.as_uuid(),
            stock_code: s.stock_code.to_string(),
            display_label: s.display_label,
            base_unit: s.base_unit,
        }
    }
}

impl SearchHitDto {
    fn new(h: SearchHit, stock: Option<&StockBySku>) -> Self {
        let skus: Vec<SearchSkuDto> = h
            .skus
            .into_iter()
            .map(|s| SearchSkuDto::new(s, stock))
            .collect();
        Self {
            available: stock.map(|_| {
                skus.iter()
                    .filter_map(|s| s.stock.as_ref().map(|st| st.available))
                    .sum()
            }),
            available_to_promise: stock.map(|_| {
                skus.iter()
                    .filter_map(|s| s.stock.as_ref().map(|st| st.available_to_promise))
                    .sum()
            }),
            product_id: h.product_id.as_uuid(),
            kind: h.kind.as_str().to_owned(),
            display_label: h.display_label,
            original_label: h.original_label,
            atc_code: h.atc_code.map(String::from),
            manufacturer_verified: h.manufacturer_name.is_some(),
            manufacturer_name: h.manufacturer_name,
            brand_name: h.brand_name,
            generic_names: h.generic_names,
            dosage_form: h.dosage_form,
            route: h.route,
            release_type: h.release_type,
            strength: h.strength,
            alternative_of: h.alternative_of.map(|p| p.as_uuid()),
            skus,
            tier: match h.tier {
                MatchTier::AtcCode => MatchTierDto::AtcCode,
                MatchTier::Exact => MatchTierDto::Exact,
                MatchTier::Prefix => MatchTierDto::Prefix,
                MatchTier::Words => MatchTierDto::Words,
            },
            matched_on: match h.matched_on {
                MatchedOn::AtcCode => MatchedOnDto::AtcCode,
                MatchedOn::Name => MatchedOnDto::Name,
                MatchedOn::SourceLabel => MatchedOnDto::SourceLabel,
                MatchedOn::Brand => MatchedOnDto::Brand,
                MatchedOn::Generic => MatchedOnDto::Generic,
                MatchedOn::Words => MatchedOnDto::Words,
            },
        }
    }
}

impl SearchResultsDto {
    /// `stock` is the branch searched for and its stock per SKU, if one was asked for.
    pub fn new(r: SearchResults, stock: Option<(Uuid, &StockBySku)>) -> Self {
        Self {
            branch_id: stock.map(|(branch, _)| branch),
            items: r
                .items
                .into_iter()
                .map(|h| SearchHitDto::new(h, stock.map(|(_, by_sku)| by_sku)))
                .collect(),
            truncated: r.truncated,
        }
    }
}
