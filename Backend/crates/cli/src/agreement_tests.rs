//! Customer price agreements against the database (BD-47, BD-52): what a customer pays is
//! their agreement price at the site, else the site's own list at their level, else the
//! organization's; an agreement's prices pass the selling site's minimum check; agreements
//! of one customer at one site never overlap.

use medina_application::AppError;
use medina_application::catalogue::search;
use medina_application::context::{Actor, IdempotencyKey, Page};
use medina_application::identity::Principal;
use medina_application::ports::costing::CostStore;
use medina_application::ports::pricing::{PriceSource, PriceStore};
use medina_application::ports::store::{IdentityStore, Organization, OrganizationStore};
use medina_application::price_agreements::{
    self, AgreementInput, AgreementLineInput, AgreementQuery, AgreementStatus, AmendmentInput,
};
use medina_application::pricing::{self, PriceChangeInput, PriceChangeView, PriceLineInput};
use medina_domain::pricing::{CostBasis, PriceLevel, Seller};
use medina_domain::settings::ProposalAction;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, CustomerId, SkuId};
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;
use time::{Date, Duration};

use crate::prototype::{act_as, location, prefixed_key};

fn key(step: &str) -> IdempotencyKey {
    prefixed_key("agreement-test", step)
}

struct World {
    store: PgDirectory,
    pool: PgPool,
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
    today: Date,
    coast_care: CustomerId,
    lakeview: CustomerId,
}

async fn customer(pool: &PgPool, name: &str) -> CustomerId {
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM customers WHERE name = $1")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("customer");
    CustomerId::from_uuid(id)
}

async fn world(pool: PgPool) -> World {
    let store = PgDirectory::new(pool.clone());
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
    let unit = units.first().expect("a sale unit");
    let average = store
        .sku_cost(org.id, sku)
        .await
        .expect("cost")
        .and_then(|c| c.average_cost)
        .expect("Synthamox is costed by the seed's receipts");
    let today = store.latest_local_date(org.id).await.expect("today");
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
        today,
        coast_care: customer(&pool, "Coast Care Pharmacy (dev)").await,
        lakeview: customer(&pool, "Lakeview Chemists (dev)").await,
        store,
        pool,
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

    fn day(&self, offset: i64) -> String {
        (self.today + Duration::days(offset)).to_string()
    }

    async fn agreement(
        &self,
        step: &str,
        customer: CustomerId,
        branch: BranchId,
        from: i64,
        to: i64,
        price: Decimal,
    ) -> Result<PriceChangeView, AppError> {
        price_agreements::create_agreement(
            &self.store,
            &self.finance,
            None,
            key(&format!("{step}.create")),
            &AgreementInput {
                customer,
                branch,
                valid_from: self.day(from),
                valid_to: self.day(to),
                reason: Some("Agreement test".into()),
                lines: vec![AgreementLineInput {
                    sku: self.sku,
                    unit_code: self.unit.clone(),
                    price: price.to_string(),
                }],
            },
        )
        .await
    }

    /// A one-line request on the organization list or a branch's own list.
    async fn list_price(&self, step: &str, branch: Option<BranchId>, price: Decimal) {
        let v = pricing::create_change(
            &self.store,
            &self.finance,
            None,
            key(&format!("{step}.create")),
            &PriceChangeInput {
                sku: self.sku,
                branch,
                effective_from: self.day(0),
                reason: Some("Agreement test list price".into()),
                lines: vec![PriceLineInput {
                    level: PriceLevel::Wholesale,
                    unit_code: self.unit.clone(),
                    price: price.to_string(),
                }],
            },
        )
        .await
        .expect("list draft");
        self.approve(step, &v, false).await.expect("list approve");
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
            override_below.then_some("Volume agreement"),
            override_below,
        )
        .await
    }

    /// Submitted by finance, approved by the director.
    async fn approve(
        &self,
        step: &str,
        v: &PriceChangeView,
        override_below: bool,
    ) -> Result<PriceChangeView, AppError> {
        let v = self
            .step(
                &format!("{step}.submit"),
                &self.finance,
                v,
                ProposalAction::Submit,
                false,
            )
            .await?;
        self.step(
            &format!("{step}.approve"),
            &self.director,
            &v,
            ProposalAction::Approve,
            override_below,
        )
        .await
    }

    /// (price, source, PCR number) of the unit for the customer at the site on the day.
    async fn pays(
        &self,
        customer: CustomerId,
        branch: BranchId,
        offset: i64,
    ) -> Option<(Decimal, PriceSource, i32)> {
        let found = price_agreements::customer_prices(
            &self.store,
            &self.finance,
            customer,
            self.sku,
            branch,
            Some(&self.day(offset)),
        )
        .await
        .expect("customer prices");
        found
            .units
            .into_iter()
            .find(|(u, _)| u.unit_code == self.unit)
            .and_then(|(_, p)| p)
            .map(|p| (p.price.price, p.source, p.price.price_change_number))
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_agreement_beats_the_branch_list_which_beats_the_organization_list(pool: PgPool) {
    let w = world(pool).await;
    let minimum = w.minimum().await;
    let org_price = (minimum * Decimal::from(3)).round_dp(0);
    let branch_price = (minimum * Decimal::from(5) / Decimal::from(2)).round_dp(0);
    let agreed = (minimum * Decimal::from(2)).round_dp(0);

    // The seed's agreement: Coast Care pays its agreement price at Mombasa today.
    let seeded = w.pays(w.coast_care, w.branch_a, 0).await.expect("seeded");
    assert_eq!(seeded.1, PriceSource::Agreement);

    // Lakeview at Branch B: nothing, then the organization list, then the branch's own.
    assert_eq!(w.pays(w.lakeview, w.branch_b, 0).await, None);
    w.list_price("org", None, org_price).await;
    assert_eq!(
        w.pays(w.lakeview, w.branch_b, 0).await.map(|p| (p.0, p.1)),
        Some((org_price, PriceSource::Organization))
    );
    w.list_price("branch-b", Some(w.branch_b), branch_price)
        .await;
    assert_eq!(
        w.pays(w.lakeview, w.branch_b, 0).await.map(|p| (p.0, p.1)),
        Some((branch_price, PriceSource::Branch))
    );

    // Lakeview's agreement at Branch B, for 30 days, approved by a second person.
    let v = w
        .agreement("lakeview", w.lakeview, w.branch_b, 0, 30, agreed)
        .await
        .expect("agreement");
    let a = v.change.agreement.clone().expect("an agreement request");
    assert_eq!(a.branch_id, w.branch_b);
    assert_eq!(v.seller, Seller::Branch);
    // Not in force until approved.
    assert_eq!(
        w.pays(w.lakeview, w.branch_b, 0).await.map(|p| p.1),
        Some(PriceSource::Branch)
    );
    let approved = w.approve("lakeview", &v, false).await.expect("approve");
    let paid = w.pays(w.lakeview, w.branch_b, 0).await.expect("price");
    assert_eq!(
        paid,
        (agreed, PriceSource::Agreement, approved.change.number)
    );
    // Its last day still, then the branch list again once it has expired.
    assert_eq!(
        w.pays(w.lakeview, w.branch_b, 30).await.map(|p| p.1),
        Some(PriceSource::Agreement)
    );
    assert_eq!(
        w.pays(w.lakeview, w.branch_b, 31).await.map(|p| (p.0, p.1)),
        Some((branch_price, PriceSource::Branch))
    );
    // Another customer at the same branch, and Lakeview at another site, are not affected.
    assert_eq!(
        w.pays(w.coast_care, w.branch_b, 0).await.map(|p| p.1),
        Some(PriceSource::Branch)
    );
    assert_eq!(
        w.pays(w.lakeview, w.main, 0).await.map(|p| p.1),
        Some(PriceSource::Organization)
    );
    // The agreement's price never shows as a branch or organization list price.
    let (listed, _) = w
        .store
        .prices(
            w.finance.organization_id(),
            w.sku,
            w.today,
            Some(w.branch_b),
        )
        .await
        .expect("prices");
    assert!(listed.iter().all(|p| p.agreement_number.is_none()));

    let list = price_agreements::list_agreements(
        &w.store,
        &w.finance,
        &AgreementQuery {
            customer: Some(w.lakeview),
            ..Default::default()
        },
    )
    .await
    .expect("list");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].status, AgreementStatus::Active);
    let ending = price_agreements::list_agreements(
        &w.store,
        &w.finance,
        &AgreementQuery {
            customer: Some(w.lakeview),
            ending_within_days: Some(10),
            ..Default::default()
        },
    )
    .await
    .expect("ending");
    assert!(ending.is_empty(), "ends in 30 days");
}

#[sqlx::test(migrations = "../../migrations")]
async fn agreements_of_a_customer_at_a_site_never_overlap(pool: PgPool) {
    let w = world(pool).await;
    let price = (w.minimum().await * Decimal::from(2)).round_dp(0);
    let first = w
        .agreement("one", w.lakeview, w.branch_b, 0, 30, price)
        .await
        .expect("first");
    let overlap = w
        .agreement("two", w.lakeview, w.branch_b, 30, 60, price)
        .await;
    assert!(
        matches!(
            &overlap,
            Err(AppError::Precondition {
                code: "AGREEMENT_OVERLAPS",
                ..
            })
        ),
        "{overlap:?}"
    );
    // The day after, another site, or another customer: allowed.
    w.agreement("three", w.lakeview, w.branch_b, 31, 60, price)
        .await
        .expect("after");
    w.agreement("four", w.lakeview, w.branch_a, 0, 30, price)
        .await
        .expect("another site");
    w.agreement("five", w.coast_care, w.branch_b, 0, 30, price)
        .await
        .expect("another customer");
    // A withdrawn agreement holds no period.
    w.step(
        "one.withdraw",
        &w.finance,
        &first,
        ProposalAction::Withdraw,
        false,
    )
    .await
    .expect("withdraw");
    w.agreement("six", w.lakeview, w.branch_b, 0, 10, price)
        .await
        .expect("over a withdrawn one");
    // The database refuses an overlap the application let through.
    let refused = sqlx::query(
        "INSERT INTO price_lists (id, organization_id, kind, name, customer_id,
             selling_branch_id, agreement_number, valid_from, valid_to, created_by)
         SELECT gen_random_uuid(), organization_id, 'customer', 'overlap', customer_id,
                selling_branch_id, 999, valid_from, valid_to, created_by
         FROM price_lists WHERE kind = 'customer' AND agreement_number = (
             SELECT max(agreement_number) FROM price_lists WHERE kind = 'customer')",
    )
    .execute(&w.pool)
    .await;
    let code = refused
        .expect_err("overlap")
        .as_database_error()
        .and_then(|e| e.code().map(|c| c.into_owned()));
    assert_eq!(code.as_deref(), Some("23P01"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_agreement_price_under_the_minimum_needs_the_override(pool: PgPool) {
    let w = world(pool).await;
    let minimum = w.minimum().await;
    let below = minimum - Decimal::ONE;
    let v = w
        .agreement("below", w.lakeview, w.branch_a, 0, 30, below)
        .await
        .expect("draft");
    assert_eq!(v.needs_override, Some(true));
    let refused = w.approve("below", &v, false).await;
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
    let submitted = w
        .store
        .get_change(w.finance.organization_id(), v.change.id)
        .await
        .expect("read")
        .expect("found");
    let approved = pricing::step_change(
        &w.store,
        &w.director,
        None,
        key("below.approve.override"),
        submitted.id,
        submitted.version,
        ProposalAction::Approve,
        Some("Volume agreement"),
        true,
    )
    .await
    .expect("override");
    assert!(approved.change.below_minimum_overridden);
    let id = approved.change.agreement.as_ref().expect("agreement").id;

    // Finance reads the minimum and margin; a telesales agent at the branch reads the agreed
    // and list prices only (BD-43), and cannot draft.
    let full = price_agreements::get_agreement(&w.store, &w.finance, id)
        .await
        .expect("finance");
    let figures = full.lines[0].figures.as_ref().expect("figures");
    assert_eq!(figures.below_minimum, Some(true));
    assert!(figures.minimum_price.is_some() && figures.margin_percent.is_some());
    assert!(!full.changes.is_empty());
    let quoted = price_agreements::get_agreement(&w.store, &w.agent, id)
        .await
        .expect("agent");
    assert_eq!(quoted.lines.len(), 1);
    assert!(quoted.lines.iter().all(|l| l.figures.is_none()));
    assert!(quoted.changes.is_empty() && quoted.open_change.is_none());
    assert!(matches!(
        w.store_agent_draft().await,
        Err(AppError::Forbidden(_))
    ));

    // An amendment: one open at a time, within the period.
    let amend = |step: &'static str, from: i64| {
        let w = &w;
        async move {
            price_agreements::amend_agreement(
                &w.store,
                &w.finance,
                None,
                key(step),
                id,
                &AmendmentInput {
                    effective_from: w.day(from),
                    reason: Some("Amendment test".into()),
                    lines: vec![AgreementLineInput {
                        sku: w.sku,
                        unit_code: w.unit.clone(),
                        price: (minimum * Decimal::from(2)).round_dp(0).to_string(),
                    }],
                },
            )
            .await
        }
    };
    let outside = amend("amend.outside", 31).await;
    assert!(
        matches!(&outside, Err(AppError::Validation(e)) if e[0].field == "effective_from"),
        "{outside:?}"
    );
    amend("amend.one", 1).await.expect("amendment");
    assert!(matches!(
        amend("amend.two", 2).await,
        Err(AppError::InvalidState(_))
    ));
    let agreements =
        price_agreements::list_agreements(&w.store, &w.agent, &AgreementQuery::default())
            .await
            .expect("agent list");
    assert!(agreements.iter().all(|a| a.branch.id == w.branch_a));
    assert!(
        agreements
            .iter()
            .any(|a| a.agreement.reference.id == id && a.open_amendment)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_main_warehouse_sells_under_an_agreement_on_the_company_cost(pool: PgPool) {
    let w = world(pool).await;
    let price = (w.minimum().await * Decimal::from(2)).round_dp(0);
    let v = w
        .agreement("main", w.lakeview, w.main, 0, 30, price)
        .await
        .expect("an agreement at the main warehouse");
    assert_eq!(v.seller, Seller::Organization);
    w.approve("main", &v, false).await.expect("approve");
    assert_eq!(
        w.pays(w.lakeview, w.main, 0).await.map(|p| (p.0, p.1)),
        Some((price, PriceSource::Agreement))
    );
}

impl World {
    async fn store_agent_draft(&self) -> Result<PriceChangeView, AppError> {
        price_agreements::create_agreement(
            &self.store,
            &self.agent,
            None,
            key("agent.create"),
            &AgreementInput {
                customer: self.lakeview,
                branch: self.branch_a,
                valid_from: self.day(40),
                valid_to: self.day(50),
                reason: Some("Not allowed".into()),
                lines: vec![AgreementLineInput {
                    sku: self.sku,
                    unit_code: self.unit.clone(),
                    price: "1000.00".into(),
                }],
            },
        )
        .await
    }
}

// Review 2026-12-08: the overlap guard ran only when an agreement was made, so an agreement
// whose first request was withdrawn could be revived by an amendment over a newer one.
#[sqlx::test(migrations = "../../migrations")]
async fn a_withdrawn_agreement_is_not_revived_over_a_newer_one(pool: PgPool) {
    let w = world(pool).await;
    let price = (w.minimum().await * Decimal::from(2)).round_dp(0);
    let old = w
        .agreement("old", w.lakeview, w.branch_b, 0, 30, price)
        .await
        .expect("old");
    w.step(
        "old.withdraw",
        &w.finance,
        &old,
        ProposalAction::Withdraw,
        false,
    )
    .await
    .expect("withdraw");
    let new = w
        .agreement("new", w.lakeview, w.branch_b, 0, 30, price)
        .await
        .expect("new over the withdrawn one");
    w.approve("new", &new, false).await.expect("approve new");
    let old_id = old.change.agreement.as_ref().expect("an agreement").id;
    let revived = price_agreements::amend_agreement(
        &w.store,
        &w.finance,
        None,
        key("old.amend"),
        old_id,
        &AmendmentInput {
            effective_from: w.day(0),
            reason: Some("Revive".into()),
            lines: vec![AgreementLineInput {
                sku: w.sku,
                unit_code: w.unit.clone(),
                price: (price + Decimal::ONE).to_string(),
            }],
        },
    )
    .await;
    assert!(
        matches!(
            &revived,
            Err(AppError::Precondition {
                code: "AGREEMENT_OVERLAPS",
                ..
            })
        ),
        "{revived:?}"
    );
}

// Review 2026-12-08: two amendments made at the same moment both stayed open. The store
// refuses a second open request under the agreement's lock, and the database does too.
#[sqlx::test(migrations = "../../migrations")]
async fn an_agreement_has_one_request_open_at_a_time(pool: PgPool) {
    use medina_application::ports::pricing::{NewPriceChange, NewPriceLine};
    let w = world(pool).await;
    let price = (w.minimum().await * Decimal::from(2)).round_dp(0);
    let open = w
        .agreement("open", w.lakeview, w.branch_a, 0, 30, price)
        .await
        .expect("agreement");
    let a = open.change.agreement.clone().expect("an agreement");
    // What a racing amendment does once the application's check has passed.
    let second = w
        .store
        .create_change(
            &w.finance.command(None, Some(key("second"))),
            &NewPriceChange {
                sku: None,
                branch: None,
                agreement: Some(a.id),
                effective_from: a.valid_from,
                reason: "Second".into(),
                lines: open
                    .change
                    .lines
                    .iter()
                    .map(|l| NewPriceLine {
                        sku: l.sku_id,
                        level: l.level,
                        unit_code: l.unit_code.clone(),
                        sku_uom_id: l.sku_uom_id,
                        base_quantity: l.base_quantity,
                        requested_price: l.requested_price,
                        price: l.price + Decimal::ONE,
                    })
                    .collect(),
            },
        )
        .await;
    assert!(
        matches!(
            &second,
            Err(AppError::Precondition {
                code: "AGREEMENT_CHANGE_OPEN",
                ..
            })
        ),
        "{second:?}"
    );
    // The database's own guard: a copy of the open request is refused.
    let refused = sqlx::query(
        "INSERT INTO price_changes
         SELECT (jsonb_populate_record(NULL::price_changes,
                     to_jsonb(c) || jsonb_build_object('id', gen_random_uuid(),
                                                       'number', c.number + 1000))).*
         FROM price_changes c WHERE c.id = $1",
    )
    .bind(open.change.id.as_uuid())
    .execute(&w.pool)
    .await;
    let code = refused
        .expect_err("a second open request")
        .as_database_error()
        .and_then(|e| e.code().map(|c| c.into_owned()));
    assert_eq!(code.as_deref(), Some("23P01"));
}

// Review 2026-12-08: a draft's date could be moved out of the agreement's period.
#[sqlx::test(migrations = "../../migrations")]
async fn an_agreement_request_keeps_to_the_agreement_period(pool: PgPool) {
    let w = world(pool).await;
    let price = (w.minimum().await * Decimal::from(2)).round_dp(0);
    let v = w
        .agreement("period", w.coast_care, w.branch_b, 5, 30, price)
        .await
        .expect("agreement");
    let edit = |step: &'static str, offset: i64| {
        let w = &w;
        let v = &v;
        async move {
            pricing::update_change(
                &w.store,
                &w.finance,
                Some(step.into()),
                v.change.id,
                v.change.version,
                &pricing::PriceChangePatch {
                    effective_from: Some(w.day(offset)),
                    reason: None,
                    lines: None,
                },
            )
            .await
        }
    };
    // The first request starts the agreement: later inside the period, or after it, is refused.
    for (step, offset) in [("later", 12), ("after", 31)] {
        let refused = edit(step, offset).await;
        assert!(
            matches!(&refused, Err(AppError::Validation(f)) if f[0].field == "effective_from"),
            "{step}: {refused:?}"
        );
    }
}
