//! Catalogue search (increment 2c, reduced for the 5 Dec prototype).
//!
//! Finds approved products by ATC code, name, source wording, brand or generic name. Only
//! exact and prefix matches are offered, each saying why it matched; nothing fuzzy is
//! returned, so a caller never gets a guess presented as a match.

use medina_domain::catalogue::atc::AtcCode;
use medina_domain::catalogue::classification::ProductKind;
use medina_domain::catalogue::naming::StockCode;
use medina_domain::shared::ids::{OrganizationId, ProductId, SkuId};
use serde::{Deserialize, Serialize};

use crate::error::AppResult;

/// How strongly a product matched, best first. Results are ordered by tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchTier {
    /// The query is an ATC code (or its group) and the product's code is in it.
    AtcCode,
    /// A name equals the query.
    Exact,
    /// A name starts with the query (a number in it is never cut: "500" does not start
    /// "5000").
    Prefix,
    /// Every word of the query starts a word of the product's names, in any order.
    Words,
}

/// Which text matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchedOn {
    AtcCode,
    /// The product's catalogue label.
    Name,
    /// The wording the product came with (an imported list's product name).
    SourceLabel,
    Brand,
    /// An active ingredient's name.
    Generic,
    /// Several of the above, word by word.
    Words,
}

/// An approved SKU of a product: what is stocked and sold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkuHit {
    pub id: SkuId,
    pub stock_code: StockCode,
    pub display_label: String,
    pub base_unit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub product_id: ProductId,
    pub kind: ProductKind,
    pub display_label: String,
    pub original_label: Option<String>,
    pub atc_code: Option<AtcCode>,
    /// `None` while the manufacturer is not verified.
    pub manufacturer_name: Option<String>,
    pub brand_name: Option<String>,
    /// Active ingredients by name, alphabetically; empty for devices and other goods.
    pub generic_names: Vec<String>,
    /// Medicines only: `dosage_form`, `route`, `release_type` as stored.
    pub dosage_form: Option<String>,
    pub route: Option<String>,
    pub release_type: Option<String>,
    /// The active ingredients' strengths as printed, in ingredient name order: `500 mg`,
    /// `500 mg + 125 mg`, `250 mg/5 mL`; `None` for devices and other goods.
    #[serde(default)]
    pub strength: Option<String>,
    /// Set on an alternative: the matched product with the same active ingredients at the
    /// same strengths (a different brand or maker). `None` on a match.
    #[serde(default)]
    pub alternative_of: Option<ProductId>,
    /// Approved SKUs, by stock code. A product imported from a list has none until
    /// someone adds one.
    pub skus: Vec<SkuHit>,
    pub tier: MatchTier,
    pub matched_on: MatchedOn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    pub items: Vec<SearchHit>,
    /// More products matched than `limit`; the caller should narrow the query.
    pub truncated: bool,
}

/// Narrowing and widening a search (order entry: Form, Strength, alternatives).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Only this dosage form (`tablet`, `syrup` …, as stored).
    pub dosage_form: Option<String>,
    /// Only this strength, compared without spaces or case (`500mg` is `500 mg`); a product
    /// of several ingredients matches its whole strength or any one ingredient's.
    pub strength: Option<String>,
    /// Also list, after the matches, the other approved products with the same active
    /// ingredients at the same strengths (at most `limit` more).
    pub alternatives: bool,
}

pub trait CatalogueSearch: Send + Sync {
    /// Approved products of the organization matching `query` (as typed; the store puts
    /// it in search form), best tier first, then by label. At most `limit`, then the
    /// alternatives when asked for.
    fn search_products(
        &self,
        organization: OrganizationId,
        query: &str,
        limit: u32,
        options: &SearchOptions,
    ) -> impl Future<Output = AppResult<SearchResults>> + Send;
}
