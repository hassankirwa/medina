//! Catalogue search response shapes (increment 2c, reduced).

use medina_application::ports::search::{MatchTier, MatchedOn, SearchHit, SearchResults, SkuHit};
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
    /// Approved SKUs by stock code. Empty until one is added: products imported from a
    /// list have none yet.
    pub skus: Vec<SearchSkuDto>,
    pub tier: MatchTierDto,
    pub matched_on: MatchedOnDto,
}

/// Search results. Stock and availability are not included: stock is not tracked yet
/// (increment 3), and a missing figure is never shown as zero.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResultsDto {
    pub items: Vec<SearchHitDto>,
    /// More products matched than `limit`: narrow the query.
    pub truncated: bool,
}

impl From<SkuHit> for SearchSkuDto {
    fn from(s: SkuHit) -> Self {
        Self {
            id: s.id.as_uuid(),
            stock_code: s.stock_code.to_string(),
            display_label: s.display_label,
            base_unit: s.base_unit,
        }
    }
}

impl From<SearchHit> for SearchHitDto {
    fn from(h: SearchHit) -> Self {
        Self {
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
            skus: h.skus.into_iter().map(Into::into).collect(),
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

impl From<SearchResults> for SearchResultsDto {
    fn from(r: SearchResults) -> Self {
        Self {
            items: r.items.into_iter().map(Into::into).collect(),
            truncated: r.truncated,
        }
    }
}
