//! Catalogue search use case (increment 2c, reduced).

use medina_domain::identity::Permission;

use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use medina_domain::catalogue::classification::DosageForm;

use crate::ports::search::{CatalogueSearch, SearchOptions, SearchResults};

/// Results per search when the caller does not say.
pub const DEFAULT_SEARCH_LIMIT: u32 = 20;
/// Most results per search: a search is for finding one product, not for listing.
pub const MAX_SEARCH_LIMIT: u32 = 50;
/// Longest query, in characters.
pub const MAX_QUERY_CHARS: usize = 100;

/// Checks a query: 1-100 characters with at least two letters or digits, so a search
/// never lists the whole catalogue.
pub fn search_query(raw: Option<&str>) -> AppResult<&str> {
    let query = raw.unwrap_or_default().trim();
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(AppError::field(
            "q",
            format!("must be at most {MAX_QUERY_CHARS} characters"),
        ));
    }
    if query.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
        return Err(AppError::field(
            "q",
            "type at least two letters or digits to search",
        ));
    }
    Ok(query)
}

/// Finds approved products by ATC code, name, source wording, brand or generic name.
/// Needs `catalogue.read`.
pub async fn search_products<S: CatalogueSearch>(
    store: &S,
    principal: &Principal,
    query: Option<&str>,
    limit: Option<u32>,
) -> AppResult<SearchResults> {
    search_products_with(store, principal, query, limit, &SearchOptions::default()).await
}

/// A strength as typed, in the form the store compares: no spaces, lower case, `µg` as
/// `mcg`; at most 40 characters.
pub fn strength_filter(raw: Option<&str>) -> AppResult<Option<String>> {
    let Some(t) = raw.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    if t.chars().count() > 40 {
        return Err(AppError::field("strength", "must be at most 40 characters"));
    }
    let norm: String = t
        .to_lowercase()
        .replace('µ', "mc")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    Ok(Some(norm))
}

/// [`search_products`] narrowed by dosage form and strength, with alternatives (same active
/// ingredients at the same strengths) when asked for: order entry's Find medicines.
pub async fn search_products_with<S: CatalogueSearch>(
    store: &S,
    principal: &Principal,
    query: Option<&str>,
    limit: Option<u32>,
    options: &SearchOptions,
) -> AppResult<SearchResults> {
    if let Some(form) = options.dosage_form.as_deref()
        && form.parse::<DosageForm>().is_err()
    {
        return Err(AppError::field("dosage_form", "is not a dosage form"));
    }
    principal.require(Permission::CatalogueRead)?;
    let query = search_query(query)?;
    let limit = limit.unwrap_or(DEFAULT_SEARCH_LIMIT);
    if !(1..=MAX_SEARCH_LIMIT).contains(&limit) {
        return Err(AppError::field(
            "limit",
            format!("must be between 1 and {MAX_SEARCH_LIMIT}"),
        ));
    }
    let options = SearchOptions {
        strength: strength_filter(options.strength.as_deref())?,
        ..options.clone()
    };
    store
        .search_products(principal.organization_id(), query, limit, &options)
        .await
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use medina_domain::identity::{Access, BranchScope};
    use medina_domain::shared::ids::OrganizationId;

    use super::*;

    #[derive(Default)]
    struct FakeSearch {
        asked: Mutex<Option<(OrganizationId, String, u32)>>,
    }

    impl CatalogueSearch for FakeSearch {
        async fn search_products(
            &self,
            org: OrganizationId,
            query: &str,
            limit: u32,
            _options: &SearchOptions,
        ) -> AppResult<SearchResults> {
            *self.asked.lock().expect("lock") = Some((org, query.to_owned(), limit));
            Ok(SearchResults {
                items: Vec::new(),
                truncated: false,
            })
        }
    }

    fn with(permissions: &[Permission]) -> Principal {
        Principal::for_tests(Access::new(
            permissions.iter().copied(),
            BranchScope::Only(BTreeSet::new()),
        ))
    }

    #[test]
    fn a_query_needs_two_letters_or_digits_and_fits_100_characters() {
        assert_eq!(search_query(Some("  Amoxil 500 ")), Ok("Amoxil 500"));
        assert_eq!(search_query(Some("j01")), Ok("j01"));
        assert_eq!(search_query(Some("é5")), Ok("é5"));
        for short in [
            None,
            Some(""),
            Some("   "),
            Some("a"),
            Some("a -/"),
            Some("--"),
        ] {
            assert!(
                matches!(search_query(short), Err(AppError::Validation(_))),
                "{short:?}"
            );
        }
        let longest = "a".repeat(MAX_QUERY_CHARS);
        assert!(search_query(Some(&longest)).is_ok());
        assert!(search_query(Some(&format!("{longest}a"))).is_err());
    }

    #[tokio::test]
    async fn searching_needs_catalogue_read_and_a_bounded_limit() {
        let store = FakeSearch::default();
        let others = with(&[Permission::ImportStage, Permission::CatalogueDraft]);
        assert!(matches!(
            search_products(&store, &others, Some("amoxil"), None).await,
            Err(AppError::Forbidden(_))
        ));
        let reader = with(&[Permission::CatalogueRead]);
        for limit in [0, MAX_SEARCH_LIMIT + 1] {
            assert!(matches!(
                search_products(&store, &reader, Some("amoxil"), Some(limit)).await,
                Err(AppError::Validation(_))
            ));
        }
        assert!(store.asked.lock().expect("lock").is_none());

        search_products(&store, &reader, Some(" amoxil "), None)
            .await
            .expect("searched");
        assert_eq!(
            store.asked.lock().expect("lock").clone(),
            Some((
                reader.organization_id(),
                "amoxil".into(),
                DEFAULT_SEARCH_LIMIT
            ))
        );
        search_products(&store, &reader, Some("amoxil"), Some(MAX_SEARCH_LIMIT))
            .await
            .expect("searched");
        assert_eq!(
            store.asked.lock().expect("lock").as_ref().map(|a| a.2),
            Some(MAX_SEARCH_LIMIT)
        );
    }

    #[test]
    fn strengths_compare_without_spaces_or_case() {
        assert_eq!(
            strength_filter(Some(" 500 MG ")).unwrap(),
            Some("500mg".into())
        );
        assert_eq!(
            strength_filter(Some("250 mg/5 mL")).unwrap(),
            Some("250mg/5ml".into())
        );
        assert_eq!(
            strength_filter(Some("50 µg")).unwrap(),
            Some("50mcg".into())
        );
        assert_eq!(strength_filter(Some("  ")).unwrap(), None);
        assert!(strength_filter(Some(&"5".repeat(41))).is_err());
    }

    #[tokio::test]
    async fn an_unknown_dosage_form_is_refused() {
        let store = FakeSearch::default();
        let reader = with(&[Permission::CatalogueRead]);
        let options = SearchOptions {
            dosage_form: Some("teapot".into()),
            ..SearchOptions::default()
        };
        assert!(matches!(
            search_products_with(&store, &reader, Some("amoxil"), None, &options).await,
            Err(AppError::Validation(_))
        ));
        let options = SearchOptions {
            dosage_form: Some("tablet".into()),
            ..SearchOptions::default()
        };
        search_products_with(&store, &reader, Some("amoxil"), None, &options)
            .await
            .expect("searched");
    }
}
