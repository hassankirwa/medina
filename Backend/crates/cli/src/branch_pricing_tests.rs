//! Branch prices against the database (BD-44): a branch's own price wins over the
//! organization's at that branch only; both are checked against the branch minimum, the
//! branch cost being the transfer price; and the main warehouse has no list of its own.

use medina_application::AppError;
use medina_application::catalogue::search;
use medina_application::context::{Actor, IdempotencyKey, Page};
use medina_application::identity::Principal;
use medina_application::ports::costing::CostStore;
use medina_application::ports::pricing::PriceChangeFilter;
use medina_application::ports::pricing::PriceStore;
use medina_application::ports::store::{IdentityStore, Organization, OrganizationStore};
use medina_application::pricing::{
    self, ListChangeInput, ListLineInput, PriceChangeInput, PriceChangePatch, PriceChangeView,
    PriceLineInput, PriceListQuery,
};
use medina_domain::pricing::{CostBasis, PriceLevel, Seller};
use medina_domain::settings::ProposalAction;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, SkuId};
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;

use crate::prototype::{act_as, location, prefixed_key};

fn key(step: &str) -> IdempotencyKey {
    prefixed_key("branch-pricing-test", step)
}

struct World {
    store: PgDirectory,
    finance: Principal,
    director: Principal,
    agent: Principal,
    main: BranchId,
    branch_a: BranchId,
    branch_b: BranchId,
    sku: SkuId,
    unit: String,
    base: i64,
    average: Decimal,
}

async fn world(pool: PgPool) -> World {
    let store = PgDirectory::new(pool);
    let operator = Actor::OperatorCli {
        label: "cli:test".into(),
    };
    crate::seed::run(&store, &operator).await.expect("seed");
    let org: Organization = store
        .find_organization("MEDINA")
        .await
        .expect("organization")
        .expect("organization");
    let members = store
        .list_members(
            org.id,
            Page::new(Some(Page::MAX_LIMIT), None).expect("page"),
        )
        .await
        .expect("members")
        .items;
    let who = |email: &'static str| act_as(&store, &org, &members, email);
    let finance = who("finance@medina.test").await.expect("finance");
    let director = who("director@medina.test").await.expect("director");
    let agent = who("agent.a@medina.test").await.expect("agent");
    let (main, _) = location(&store, &org, "MAIN", "MAIN.WH")
        .await
        .expect("MAIN");
    let (branch_a, _) = location(&store, &org, "BR-A", "BR-A.STORE")
        .await
        .expect("BR-A");
    let (branch_b, _) = location(&store, &org, "BR-B", "BR-B.STORE")
        .await
        .expect("BR-B");
    let found = search::search_products(&store, &finance, Some("Synthamox"), None)
        .await
        .expect("search");
    let sku = found.items[0].skus[0].id;
    let units = store.sale_units(org.id, sku).await.expect("units");
    let unit = units.last().expect("a sale unit");
    let average = store
        .sku_cost(org.id, sku)
        .await
        .expect("cost")
        .and_then(|c| c.average_cost)
        .expect("Synthamox is costed by the seed's receipts");
    World {
        finance,
        director,
        agent,
        main,
        branch_a,
        branch_b,
        sku,
        unit: unit.unit_code.clone(),
        base: unit.base_quantity,
        average,
        store,
    }
}

impl World {
    /// The branch minimum of the unit: (cost × base) × 1.02 × 1.10 up to the cent.
    async fn minimum(&self) -> Decimal {
        let (_, s) = medina_application::settings::effective_pricing(
            &self.store,
            self.finance.organization_id(),
        )
        .await
        .expect("settings");
        let costs = CostBasis::new(
            Seller::Branch,
            medina_domain::pricing::unit_cost(Some(self.average), self.base),
            Some(&s),
        );
        medina_domain::pricing::check(Decimal::ONE, costs, Some(&s))
            .minimum_price
            .expect("a minimum")
    }

    async fn draft(&self, step: &str, branch: Option<BranchId>, price: Decimal) -> PriceChangeView {
        pricing::create_change(
            &self.store,
            &self.finance,
            None,
            key(&format!("{step}.create")),
            &PriceChangeInput {
                sku: self.sku,
                branch,
                effective_from: pricing_today(&self.store, &self.finance).await,
                reason: Some("Branch pricing test".into()),
                lines: vec![PriceLineInput {
                    level: PriceLevel::Wholesale,
                    unit_code: self.unit.clone(),
                    price: price.to_string(),
                }],
            },
        )
        .await
        .expect("draft")
    }

    async fn step(
        &self,
        step: &str,
        who: &Principal,
        v: &PriceChangeView,
        action: ProposalAction,
        override_below: bool,
    ) -> Result<PriceChangeView, AppError> {
        pricing::step_change(
            &self.store,
            who,
            None,
            key(step),
            v.change.id,
            v.change.version,
            action,
            override_below.then_some("Clearing slow stock"),
            override_below,
        )
        .await
    }
}

async fn pricing_today(store: &PgDirectory, who: &Principal) -> String {
    store
        .latest_local_date(who.organization_id())
        .await
        .expect("today")
        .to_string()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_branch_sells_at_its_own_price_checked_on_its_branch_cost(pool: PgPool) {
    let w = world(pool).await;
    let minimum = w.minimum().await;
    let above = (minimum * Decimal::from(2)).round_dp(0);

    // The organization list: approved by the director, followed by every branch.
    let org = w.draft("org", None, above).await;
    assert_eq!(org.branch, None);
    let org = w
        .step(
            "org.submit",
            &w.finance,
            &org,
            ProposalAction::Submit,
            false,
        )
        .await
        .expect("submit");
    w.step(
        "org.approve",
        &w.director,
        &org,
        ProposalAction::Approve,
        false,
    )
    .await
    .expect("an organization price above the branch minimum needs no override");

    // Branch A's own price a shilling under its minimum (prices round to whole shillings):
    // refused without the override.
    let under = minimum.floor() - Decimal::ONE;
    let mine = w.draft("a", Some(w.branch_a), under).await;
    assert_eq!(mine.branch.as_ref().map(|b| b.id), Some(w.branch_a));
    assert_eq!(mine.lines[0].new.minimum_price, Some(minimum));
    assert_eq!(mine.lines[0].new.below_minimum, Some(true));
    assert_eq!(
        mine.lines[0]
            .current
            .as_ref()
            .map(|c| (c.price, c.branch_id)),
        Some((above, None)),
        "Branch A follows the organization price until it has its own"
    );
    let mine = w
        .step("a.submit", &w.finance, &mine, ProposalAction::Submit, false)
        .await
        .expect("submit");
    let refused = w
        .step(
            "a.approve",
            &w.director,
            &mine,
            ProposalAction::Approve,
            false,
        )
        .await;
    assert!(
        matches!(
            &refused,
            Err(AppError::Precondition {
                code: "BELOW_MINIMUM_MARKUP",
                ..
            })
        ),
        "{refused:?}"
    );
    let approved = w
        .step(
            "a.approve.override",
            &w.director,
            &mine,
            ProposalAction::Approve,
            true,
        )
        .await
        .expect("approved with the override");
    assert!(approved.change.below_minimum_overridden);

    // Branch A sells at its own price; Branch B and the main warehouse at the organization's.
    let at = |b: BranchId| pricing::sku_prices(&w.store, &w.finance, w.sku, Some(b));
    let a = at(w.branch_a).await.expect("A");
    assert_eq!(a.seller, Seller::Branch);
    assert_eq!(
        (a.in_force[0].price.price, a.in_force[0].price.branch_id),
        (under, Some(w.branch_a))
    );
    assert_eq!(
        a.in_force[0].check.and_then(|c| c.below_minimum),
        Some(true)
    );
    let b = at(w.branch_b).await.expect("B");
    assert_eq!(
        (b.in_force[0].price.price, b.in_force[0].price.branch_id),
        (above, None)
    );
    let main = at(w.main).await.expect("main");
    assert_eq!(main.seller, Seller::Organization);
    assert_eq!(main.in_force[0].price.price, above);

    // Every site at once, main warehouse first.
    let (_, sites, _) = pricing::branch_prices(&w.store, &w.finance, w.sku)
        .await
        .expect("branch prices");
    let shown: Vec<_> = sites
        .iter()
        .map(|s| (s.branch.id, s.prices[0].price.price))
        .collect();
    assert_eq!(shown.len(), 11, "every seeded branch");
    assert_eq!(shown[0], (w.main, above));
    assert!(shown.contains(&(w.branch_b, above)));
    for (branch, price) in shown {
        let expected = if branch == w.branch_a { under } else { above };
        assert_eq!(price, expected, "only branch A has its own price");
    }

    // The price lists screen: one branch price, under its minimum.
    let list = |q: PriceListQuery, who: Principal| {
        let store = &w.store;
        async move { pricing::price_list(store, &who, &q).await }
    };
    let own = list(
        PriceListQuery {
            branch_only: true,
            ..Default::default()
        },
        w.finance.clone(),
    )
    .await
    .expect("list");
    assert_eq!(own.total, 1);
    assert_eq!(own.rows[0].branch.id, w.branch_a);
    assert_eq!(own.counts.branch_prices, 1);
    assert_eq!(own.counts.below_minimum, Some(1));
    let below = list(
        PriceListQuery {
            below_minimum: true,
            ..Default::default()
        },
        w.finance.clone(),
    )
    .await
    .expect("below");
    assert!(below.rows.iter().all(|r| r.branch.id == w.branch_a));

    // A quoter at Branch A reads its prices, never the cost, and cannot filter by cost.
    let quoted = list(PriceListQuery::default(), w.agent.clone())
        .await
        .expect("quoter");
    assert!(quoted.rows.iter().all(|r| r.check.is_none()));
    assert!(quoted.rows.iter().all(|r| r.branch.id == w.branch_a));
    assert!(matches!(
        list(
            PriceListQuery {
                below_minimum: true,
                ..Default::default()
            },
            w.agent.clone()
        )
        .await,
        Err(AppError::Forbidden(_))
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_main_warehouse_sells_from_the_organization_list_only(pool: PgPool) {
    let w = world(pool).await;
    let refused = pricing::create_change(
        &w.store,
        &w.finance,
        None,
        key("main.create"),
        &PriceChangeInput {
            sku: w.sku,
            branch: Some(w.main),
            effective_from: pricing_today(&w.store, &w.finance).await,
            reason: Some("Main warehouse price".into()),
            lines: vec![PriceLineInput {
                level: PriceLevel::Wholesale,
                unit_code: w.unit.clone(),
                price: "100".into(),
            }],
        },
    )
    .await;
    assert!(
        matches!(&refused, Err(AppError::Validation(e)) if e[0].field == "branch_id"),
        "{refused:?}"
    );

    // An organization price under the branch minimum needs the override, although it is
    // above the company's own cost × 1.10.
    let minimum = w.minimum().await;
    let under = minimum.floor() - Decimal::ONE;
    let org = w.draft("org.under", None, under).await;
    assert_eq!(org.lines[0].new.minimum_price, Some(minimum));
    assert!(org.lines[0].new.unit_cost < org.lines[0].new.branch_cost);
    let org = w
        .step(
            "org.under.submit",
            &w.finance,
            &org,
            ProposalAction::Submit,
            false,
        )
        .await
        .expect("submit");
    assert!(matches!(
        w.step(
            "org.under.approve",
            &w.director,
            &org,
            ProposalAction::Approve,
            false
        )
        .await,
        Err(AppError::Precondition {
            code: "BELOW_MINIMUM_MARKUP",
            ..
        })
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn one_request_prices_many_products_and_is_approved_in_one_step(pool: PgPool) {
    let w = world(pool).await;
    let minimum = w.minimum().await;
    let above = (minimum * Decimal::from(2)).round_dp(0);
    let found = search::search_products(&w.store, &w.finance, Some("Paratestamol"), None)
        .await
        .expect("search");
    let other = found.items[0].skus[0].id;
    let org = w.finance.organization_id();
    let other_unit = w
        .store
        .sale_units(org, other)
        .await
        .expect("units")
        .last()
        .expect("a sale unit")
        .unit_code
        .clone();

    let input = ListChangeInput {
        branch: Some(w.branch_a),
        effective_from: pricing_today(&w.store, &w.finance).await,
        reason: Some("Imported Branch A prices".into()),
        lines: vec![
            ListLineInput {
                sku: w.sku,
                level: PriceLevel::Wholesale,
                unit_code: w.unit.clone(),
                price: above.to_string(),
            },
            ListLineInput {
                sku: other,
                level: PriceLevel::Wholesale,
                unit_code: other_unit.clone(),
                price: "4321".into(),
            },
        ],
    };
    // A SKU, level and unit twice is refused, naming the line.
    let mut twice = input.clone();
    twice.lines.push(twice.lines[0].clone());
    let refused =
        pricing::create_list_change(&w.store, &w.finance, None, key("twice"), &twice).await;
    assert!(
        matches!(&refused, Err(AppError::Validation(e)) if e[0].field == "lines[2]"),
        "{refused:?}"
    );

    let draft = pricing::create_list_change(&w.store, &w.finance, None, key("list"), &input)
        .await
        .expect("draft");
    assert_eq!(draft.change.sku_id, None);
    assert_eq!(draft.sku, None);
    assert_eq!(draft.product_count, 2);
    assert_eq!(
        draft.lines.iter().map(|l| l.sku.id).collect::<Vec<_>>(),
        vec![w.sku, other]
    );
    // Its prices change by importing again, not line by line.
    let edit = pricing::update_change(
        &w.store,
        &w.finance,
        None,
        draft.change.id,
        draft.change.version,
        &PriceChangePatch {
            lines: Some(vec![PriceLineInput {
                level: PriceLevel::Wholesale,
                unit_code: w.unit.clone(),
                price: "999".into(),
            }]),
            ..Default::default()
        },
    )
    .await;
    assert!(
        matches!(&edit, Err(AppError::Validation(e)) if e[0].field == "lines"),
        "{edit:?}"
    );
    // Listed under either product.
    let (page, ..) = pricing::list_changes(
        &w.store,
        &w.finance,
        &PriceChangeFilter {
            sku: Some(other),
            ..Default::default()
        },
        None,
        None,
    )
    .await
    .expect("list");
    assert_eq!(page.items[0].id, draft.change.id);

    let submitted = w
        .step(
            "list.submit",
            &w.finance,
            &draft,
            ProposalAction::Submit,
            false,
        )
        .await
        .expect("submit");
    let approved = w
        .step(
            "list.approve",
            &w.director,
            &submitted,
            ProposalAction::Approve,
            draft.needs_override == Some(true),
        )
        .await
        .expect("approved in one step");
    assert_eq!(approved.lines[0].line.average_cost, Some(w.average));

    // Branch A sells both at the new prices; Branch B still at the organization's.
    for (sku, price) in [(w.sku, above), (other, Decimal::from(4321))] {
        let at_a = pricing::sku_prices(&w.store, &w.finance, sku, Some(w.branch_a))
            .await
            .expect("A");
        assert!(
            at_a.in_force
                .iter()
                .any(|p| p.price.price == price && p.price.branch_id == Some(w.branch_a)),
            "{sku:?}"
        );
        let at_b = pricing::sku_prices(&w.store, &w.finance, sku, Some(w.branch_b))
            .await
            .expect("B");
        assert!(at_b.in_force.iter().all(|p| p.price.branch_id.is_none()));
    }
}
