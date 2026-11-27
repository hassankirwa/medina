//! Drafting catalogue records from an import and reviewing them in batches, against
//! Postgres (increments 2d.R4a-c, ADR 0011), as queued steps the worker runs (2d.R7).
//! Synthetic files only: the client's lists are confidential and never used in tests.

use medina_application::AppError;
use std::collections::BTreeMap;

use medina_application::catalogue::{
    CatalogueInput, FormulationIngredientInput, FormulationInput, IngredientInput,
    ManufacturerInput, StrengthInput,
};
use medina_application::context::{Actor, CommandMeta, IdempotencyKey};
use medina_application::imports::{FormMappingInput, read_csv};
use medina_application::ports::catalogue::{
    CatalogueRecord, CatalogueStore, FlagResolution, RecordRef, ReviewRequest,
};
use medina_application::ports::imports::{
    BatchAction, BatchReview, DraftSummary, FormMappingAction, ImportKind, ImportRun,
    ImportRunStatus, ImportStep, ImportStepKind, ImportStepStatus, ImportStore, StepError,
};
use medina_domain::catalogue::lifecycle::{
    CatalogueEntity, CatalogueStatus, DuplicateResolution, ReviewAction,
};
use medina_domain::shared::ids::IngredientId;
use medina_domain::shared::ids::{OrganizationId, UserId};
use medina_e2e::World;
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;
use uuid::Uuid;

/// Same columns as the legacy list; every value made up.
const MAKERS: &[u8] = b"MANUFACTURER_CODE,DESCRIPTION,COUNTRY,initial\r\n\
M001,Synthetic Labs Ltd,SOMEWHERE,-\r\n\
M002,Test Pharma,,-\r\n\
M003,Existing Makers Ltd,,\r\n\
M004,Twin Labs,,\r\n\
M005,TWIN LABS.,,\r\n\
,No Code Ltd,,\r\n";

struct Drafting {
    pool: PgPool,
    store: PgDirectory,
    org: OrganizationId,
    other_org: OrganizationId,
    maker: UserId,
    checker: UserId,
}

impl Drafting {
    async fn new(pool: PgPool) -> Self {
        let world = World::new(pool.clone()).await;
        let mut users = Vec::new();
        for email in ["maker@example.test", "checker@example.test"] {
            let id = Uuid::now_v7();
            sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $2)")
                .bind(id)
                .bind(email)
                .execute(&pool)
                .await
                .expect("test setup query");
            users.push(UserId::from_uuid(id));
        }
        Self {
            pool,
            store: world.directory.clone(),
            org: world.org.id,
            other_org: world.other_org.id,
            maker: users[0],
            checker: users[1],
        }
    }

    fn meta(&self) -> CommandMeta {
        self.meta_of(self.maker, None)
    }

    fn meta_of(&self, user: UserId, key: Option<String>) -> CommandMeta {
        CommandMeta {
            organization_id: self.org,
            actor: Actor::User {
                user_id: user,
                session_id: None,
            },
            request_id: None,
            idempotency: key.map(|key| IdempotencyKey {
                key,
                request_hash: "a".repeat(64),
            }),
        }
    }

    async fn parsed(&self, kind: ImportKind, bytes: &[u8]) -> ImportRun {
        let file = read_csv(kind, "list.csv", bytes).expect("readable");
        let run = self
            .store
            .stage(&self.meta(), &file)
            .await
            .expect("staged")
            .run;
        self.store
            .parse_run(&self.meta(), run.id, run.version)
            .await
            .expect("parsed")
    }

    /// Asks for a step and runs it as the worker would; the step must end done.
    async fn run_import_step(
        &self,
        meta: &CommandMeta,
        run: &ImportRun,
        kind: ImportStepKind,
    ) -> Result<ImportStep, AppError> {
        let version = (kind == ImportStepKind::Draft).then_some(run.version);
        let asked = self.store.request_step(meta, run.id, kind, version).await?;
        assert_eq!(asked.status, ImportStepStatus::Queued);
        let done = self.store.run_step(asked.id).await.expect("ran");
        assert_eq!(done.status, ImportStepStatus::Done, "{:?}", done.error);
        Ok(done)
    }

    async fn draft(&self, run: &ImportRun) -> Result<ImportRun, AppError> {
        self.run_import_step(&self.meta(), run, ImportStepKind::Draft)
            .await?;
        Ok(self
            .store
            .get_run(self.org, run.id)
            .await
            .expect("read")
            .expect("run"))
    }

    async fn manufacturer(&self, name: &str) -> Uuid {
        let draft = CatalogueInput::Manufacturer(ManufacturerInput {
            name: name.into(),
            country_code: None,
        })
        .validate()
        .expect("valid");
        match self
            .store
            .create_draft(&self.meta(), &draft)
            .await
            .expect("created")
        {
            CatalogueRecord::Manufacturer(m) => m.id.as_uuid(),
            other => panic!("{other:?}"),
        }
    }

    /// (row number, legacy code, record, linked) for a run, in file order.
    async fn links(&self, run: &ImportRun) -> Vec<(i32, Option<String>, Uuid, bool)> {
        sqlx::query_as(
            "SELECT row_number, legacy_code, record_id, linked_existing FROM import_row_records
             WHERE run_id = $1 ORDER BY row_number",
        )
        .bind(run.id.as_uuid())
        .fetch_all(&self.pool)
        .await
        .expect("links")
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(self.org.as_uuid())
            .fetch_one(&self.pool)
            .await
            .expect("count")
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_manufacturer_list_becomes_drafts_with_their_legacy_codes(pool: PgPool) {
    let t = Drafting::new(pool).await;
    let existing = t.manufacturer("Existing Makers Ltd").await;
    let run = t.parsed(ImportKind::ManufacturerList, MAKERS).await;
    let summary = run.parse_summary.clone().expect("summary");
    assert_eq!((summary.candidates, summary.in_review), (3, 3));

    let drafted = t.draft(&run).await.expect("drafted");
    assert_eq!(drafted.status, ImportRunStatus::Drafted);
    assert_eq!(drafted.version, run.version + 1);
    assert_eq!(
        drafted.draft_summary,
        Some(DraftSummary {
            drafted: 2,
            linked: 1,
            in_review: 3,
            created: counts(&[("manufacturer", 2)]),
        })
    );

    let links = t.links(&run).await;
    assert_eq!(
        links
            .iter()
            .map(|l| (l.0, l.1.clone(), l.3))
            .collect::<Vec<_>>(),
        [
            (1, Some("M001".to_owned()), false),
            (2, Some("M002".to_owned()), false),
            (3, Some("M003".to_owned()), true),
        ],
        "rows in review (repeated names, no code) become nothing"
    );
    assert_eq!(
        links[2].2, existing,
        "the same name links the record already there"
    );

    let (status, created_by, country): (String, Uuid, Option<String>) = sqlx::query_as(
        "SELECT status::text, created_by, country_code FROM manufacturers WHERE id = $1",
    )
    .bind(links[0].2)
    .fetch_one(&t.pool)
    .await
    .expect("drafted manufacturer");
    assert_eq!(status, CatalogueStatus::Draft.as_str());
    assert_eq!(created_by, t.maker.as_uuid(), "the drafts are the caller's");
    assert_eq!(
        country, None,
        "the free-text country is not turned into a code"
    );
    assert_eq!(
        t.count("SELECT count(*) FROM audit_events WHERE organization_id = $1 AND action = 'catalogue.manufacturer.created'")
            .await,
        3,
        "two drafted here, one made before"
    );
    assert_eq!(
        t.count("SELECT count(*) FROM audit_events WHERE organization_id = $1 AND action = 'imports.run.drafted'")
            .await,
        1
    );

    assert!(
        matches!(t.draft(&drafted).await, Err(AppError::InvalidState(_))),
        "drafts are made once per run"
    );
    assert!(
        matches!(
            t.parse_again(&drafted).await,
            Err(AppError::InvalidState(_))
        ),
        "and the results they came from stay"
    );
}

impl Drafting {
    async fn parse_again(&self, run: &ImportRun) -> Result<ImportRun, AppError> {
        self.store
            .parse_run(&self.meta(), run.id, run.version)
            .await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_later_file_links_codes_it_already_knows(pool: PgPool) {
    let t = Drafting::new(pool).await;
    let first = t.parsed(ImportKind::ManufacturerList, MAKERS).await;
    t.draft(&first).await.expect("drafted");
    let before = t.links(&first).await;

    // The next export renamed M001 and M002 (written m002) and added M009.
    let next = t
        .parsed(
            ImportKind::ManufacturerList,
            b"Code,Name\nM001,Synthetic Laboratories,\nm002,Test Pharmaceuticals\nM009,New Makers\n",
        )
        .await;
    let drafted = t.draft(&next).await.expect("drafted");
    assert_eq!(
        drafted.draft_summary.expect("summary"),
        DraftSummary {
            drafted: 1,
            linked: 2,
            in_review: 0,
            created: counts(&[("manufacturer", 1)]),
        }
    );
    let after = t.links(&next).await;
    assert_eq!(
        after[0].2, before[0].2,
        "M001 is the record drafted first, renamed or not"
    );
    assert_eq!(after[1].2, before[1].2);
    assert!(after[0].3 && after[1].3 && !after[2].3);
    assert_eq!(
        t.count("SELECT count(*) FROM manufacturers WHERE organization_id = $1")
            .await,
        4,
        "three from the first file, one new; nothing drafted twice"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_a_parsed_manufacturer_list_in_the_organization_is_drafted(pool: PgPool) {
    let t = Drafting::new(pool).await;
    let file = read_csv(ImportKind::ManufacturerList, "m.csv", MAKERS).expect("readable");
    let staged = t.store.stage(&t.meta(), &file).await.expect("staged").run;
    assert!(
        matches!(t.draft(&staged).await, Err(AppError::InvalidState(_))),
        "parse first"
    );

    let parsed = t.parse_again(&staged).await.expect("parsed");
    assert_eq!(t.draft(&staged).await, Err(AppError::VersionConflict));
    let foreign = CommandMeta {
        organization_id: t.other_org,
        ..t.meta()
    };
    assert_eq!(
        t.store
            .request_step(
                &foreign,
                parsed.id,
                ImportStepKind::Draft,
                Some(parsed.version)
            )
            .await,
        Err(AppError::NotFound("import run"))
    );

    let products = t
        .parsed(
            ImportKind::CatalogueList,
            b"Product,Generic Name,Strength Value,Strength Unit,Dosage Form\nX,Y,1,MG,Tablet\n",
        )
        .await;
    assert_eq!(
        t.draft(&products)
            .await
            .expect("drafted")
            .draft_summary
            .expect("summary")
            .in_review,
        1,
        "a product list without approved mappings drafts nothing"
    );
    assert_eq!(
        t.count("SELECT count(*) FROM manufacturers WHERE organization_id = $1")
            .await,
        0
    );
    assert_eq!(
        t.count("SELECT count(*) FROM import_row_records WHERE organization_id = $1")
            .await,
        0
    );
}

fn refused_by(result: Result<(), sqlx::Error>) -> String {
    match result {
        Ok(()) => panic!("database must refuse"),
        Err(e) => e
            .as_database_error()
            .and_then(|d| d.constraint().map(str::to_owned))
            .unwrap_or_else(|| panic!("refused without a constraint name: {e}")),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn row_records_are_kept_and_a_code_names_one_record(pool: PgPool) {
    let t = Drafting::new(pool).await;
    let run = t.parsed(ImportKind::ManufacturerList, MAKERS).await;
    t.draft(&run).await.expect("drafted");
    for sql in [
        "UPDATE import_row_records SET legacy_code = 'X1' WHERE run_id = $1",
        "DELETE FROM import_row_records WHERE run_id = $1",
    ] {
        assert_eq!(
            refused_by(
                sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
                    .bind(run.id.as_uuid())
                    .execute(&t.pool)
                    .await
                    .map(|_| ())
            ),
            "import_row_records_append_only",
            "{sql}"
        );
    }
    // Another drafted record under a code already used (any case) is refused.
    let refused = sqlx::query(
        "INSERT INTO import_row_records
            (organization_id, run_id, row_number, entity, record_id, legacy_code, linked_existing)
         VALUES ($1, $2, 4, 'manufacturer', $3, 'm001', false)",
    )
    .bind(t.org.as_uuid())
    .bind(run.id.as_uuid())
    .bind(Uuid::now_v7())
    .execute(&t.pool)
    .await
    .map(|_| ());
    assert_eq!(refused_by(refused), "import_row_records_legacy_code");
}

fn counts(pairs: &[(&str, i64)]) -> BTreeMap<String, i64> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
}

/// Same columns as the client's product list; every value made up.
const PRODUCTS: &[u8] =
    b"Product / SKU,generic_name (INN),strength_value,strength_unit,dosage_form,who_atc_code\r\n\
Synthol 10mg Tabs,Synthol,10,MG,Tablet,X01XX01\r\n\
Synthol Tablets 10mg,SYNTHOL,10,MG,TABLET,X01XX01\r\n\
Combo Tabs,Synthol + Testine,500 / 125,MG,Tablet,X01XX02\r\n\
Synthol 10mg Tabs,Synthol,10,MG,Tablet,X01XX01\r\n\
Test Syringe,N/A,10,ML,Medical Supply / Device,N/A\r\n\
Test Toothpaste,N/A,,,Toothpaste,N/A\r\n\
Testine Drops,Testine,1,MG,Drops,X02XX01\r\n\
Existine 5mg,Existine,5,MG,Tablet,X03XX01\r\n";

/// Record links of one row: (kind, position, record, linked).
type RowLinks = Vec<(String, i16, Uuid, bool)>;

impl Drafting {
    /// Approved mappings for the synthetic wordings: tablets, devices, other goods.
    async fn mappings(&self) {
        for (wording, outcome, medicine) in [
            ("Tablet", "medicine", Some(["tablet", "oral", "immediate"])),
            ("Medical Supply / Device", "device", None),
            ("Toothpaste", "other", None),
        ] {
            let input = FormMappingInput {
                wording: wording.into(),
                outcome: outcome.into(),
                dosage_form: medicine.map(|m| m[0].into()),
                route: medicine.map(|m| m[1].into()),
                release_type: medicine.map(|m| m[2].into()),
            };
            let proposed = self
                .store
                .propose_form_mapping(&self.meta(), &input.validate().expect("valid"))
                .await
                .expect("proposed");
            self.store
                .review_form_mapping(
                    &self.meta_of(self.checker, None),
                    proposed.id,
                    proposed.version,
                    FormMappingAction::Approve,
                )
                .await
                .expect("approved");
        }
    }

    async fn ingredient(&self, name: &str) -> Uuid {
        let draft = CatalogueInput::Ingredient(IngredientInput { name: name.into() })
            .validate()
            .expect("valid");
        self.created(&draft).await
    }

    async fn formulation(&self, ingredient: Uuid, mg: &str) -> Uuid {
        let draft = CatalogueInput::Formulation(FormulationInput {
            ingredients: vec![FormulationIngredientInput {
                ingredient_id: IngredientId::from_uuid(ingredient),
                strength: StrengthInput {
                    amount: mg.into(),
                    unit: "mg".into(),
                    per_amount: None,
                    per_unit: None,
                },
            }],
            dosage_form: "tablet".into(),
            route: "oral".into(),
            release_type: "immediate".into(),
        })
        .validate()
        .expect("valid");
        self.created(&draft).await
    }

    async fn created(&self, draft: &medina_application::ports::catalogue::CatalogueDraft) -> Uuid {
        self.store
            .create_draft(&self.meta(), draft)
            .await
            .expect("created")
            .record_ref()
            .uuid()
    }

    async fn step(&self, user: UserId, entity: CatalogueEntity, id: Uuid, action: ReviewAction) {
        let request = ReviewRequest {
            actor: user,
            action,
            comment: (action == ReviewAction::Deactivate).then(|| "withdrawn".to_owned()),
        };
        self.store
            .review(
                &self.meta_of(user, Some(Uuid::now_v7().to_string())),
                RecordRef::new(entity, id),
                &request,
            )
            .await
            .expect("reviewed");
    }

    async fn approve(&self, entity: CatalogueEntity, id: Uuid) {
        self.step(self.maker, entity, id, ReviewAction::Submit)
            .await;
        self.step(self.checker, entity, id, ReviewAction::Approve)
            .await;
    }

    /// The records each row became, by row number.
    async fn row_links(&self, run: &ImportRun) -> BTreeMap<i32, RowLinks> {
        let rows: Vec<(i32, String, i16, Uuid, bool)> = sqlx::query_as(
            "SELECT row_number, entity::text, position, record_id, linked_existing
             FROM import_row_records WHERE run_id = $1
             ORDER BY row_number, CASE entity WHEN 'ingredient' THEN 1
                 WHEN 'formulation' THEN 2 ELSE 3 END, position",
        )
        .bind(run.id.as_uuid())
        .fetch_all(&self.pool)
        .await
        .expect("links");
        let mut by_row: BTreeMap<i32, RowLinks> = BTreeMap::new();
        for (row, entity, position, id, linked) in rows {
            by_row
                .entry(row)
                .or_default()
                .push((entity, position, id, linked));
        }
        by_row
    }
}

fn ids(links: &RowLinks) -> Vec<Uuid> {
    links.iter().map(|l| l.2).collect()
}

/// (kind, position, linked) of a row's records, without their IDs.
fn shape(links: &RowLinks) -> Vec<(&str, i16, bool)> {
    links
        .iter()
        .map(|(entity, position, _, linked)| (entity.as_str(), *position, *linked))
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_product_list_becomes_unverified_product_drafts(pool: PgPool) {
    let t = Drafting::new(pool).await;
    t.mappings().await;
    let existine = t.ingredient("Existine").await;
    let run = t.parsed(ImportKind::CatalogueList, PRODUCTS).await;
    let parsed = run.parse_summary.clone().expect("summary");
    assert_eq!((parsed.candidates, parsed.in_review), (7, 1));

    let drafted = t.draft(&run).await.expect("drafted");
    assert_eq!(drafted.status, ImportRunStatus::Drafted);
    assert_eq!(
        drafted.draft_summary,
        Some(DraftSummary {
            drafted: 6,
            linked: 1,
            in_review: 1,
            created: counts(&[("formulation", 3), ("ingredient", 2), ("product", 6)]),
        })
    );

    let links = t.row_links(&run).await;
    assert_eq!(
        links.keys().copied().collect::<Vec<_>>(),
        [1, 2, 3, 4, 5, 6, 8],
        "the row in review (unmapped form) becomes nothing"
    );
    let ing = "ingredient";
    let form = "formulation";
    let prod = "product";
    assert_eq!(
        shape(&links[&1]),
        [(ing, 1, false), (form, 1, false), (prod, 1, false)]
    );
    assert_eq!(
        shape(&links[&2]),
        [(ing, 1, true), (form, 1, true), (prod, 1, false)],
        "same ingredient (any case) and formulation; other wording, so another product"
    );
    assert_eq!(
        shape(&links[&3]),
        [
            (ing, 1, true),
            (ing, 2, false),
            (form, 1, false),
            (prod, 1, false)
        ],
        "a combination: Synthol known, Testine new, at their places in the row"
    );
    assert_eq!(
        shape(&links[&4]),
        [(ing, 1, true), (form, 1, true), (prod, 1, true)],
        "the same row again links all three"
    );
    assert_eq!(ids(&links[&4]), ids(&links[&1]));
    assert_eq!(links[&2][1].2, links[&1][1].2);
    assert_eq!(shape(&links[&5]), [(prod, 1, false)]);
    assert_eq!(shape(&links[&6]), [(prod, 1, false)]);
    assert_eq!(
        shape(&links[&8]),
        [(ing, 1, true), (form, 1, false), (prod, 1, false)]
    );
    assert_eq!(
        links[&8][0].2, existine,
        "an ingredient already there by name"
    );

    // Products: drafts of the caller's, manufacturer unverified, the label kept verbatim.
    let (kind, status, manufacturer, label, formulation, created_by): (
        String,
        String,
        Option<Uuid>,
        Option<String>,
        Option<Uuid>,
        Uuid,
    ) = sqlx::query_as(
        "SELECT product_kind::text, status::text, manufacturer_id, original_label,
                formulation_id, created_by
         FROM products WHERE id = $1",
    )
    .bind(links[&1][2].2)
    .fetch_one(&t.pool)
    .await
    .expect("product");
    assert_eq!(
        (
            kind.as_str(),
            status.as_str(),
            manufacturer,
            label.as_deref()
        ),
        (
            "medicine",
            CatalogueStatus::Draft.as_str(),
            None,
            Some("Synthol 10mg Tabs")
        )
    );
    assert_eq!(formulation, Some(links[&1][1].2));
    assert_eq!(created_by, t.maker.as_uuid());

    // The row's one ATC code is kept on medicines (2c); a device's "N/A" gives none.
    let atc: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT atc_code FROM products WHERE id = ANY($1) ORDER BY original_label",
    )
    .bind(vec![links[&1][2].2, links[&5][0].2])
    .fetch_all(&t.pool)
    .await
    .expect("atc codes");
    assert_eq!(atc, [Some("X01XX01".to_owned()), None]);

    // The combination keeps each ingredient's own strength, in the row's order.
    let parts: Vec<(Uuid, String, String, i16)> = sqlx::query_as(
        "SELECT ingredient_id, trim_scale(amount)::text, unit::text, position
         FROM formulation_ingredients WHERE formulation_id = $1 ORDER BY position",
    )
    .bind(links[&3][2].2)
    .fetch_all(&t.pool)
    .await
    .expect("parts");
    assert_eq!(
        parts
            .iter()
            .map(|p| (p.0, p.1.as_str(), p.2.as_str(), p.3))
            .collect::<Vec<_>>(),
        [
            (links[&3][0].2, "500", "mg", 1),
            (links[&3][1].2, "125", "mg", 2)
        ]
    );
    let (route, release): (String, String) =
        sqlx::query_as("SELECT route::text, release_type::text FROM formulations WHERE id = $1")
            .bind(links[&3][2].2)
            .fetch_one(&t.pool)
            .await
            .expect("formulation");
    assert_eq!((route.as_str(), release.as_str()), ("oral", "immediate"));

    let (kind, name, size, label): (String, Option<String>, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT product_kind::text, name, device_attributes->>'size', original_label
             FROM products WHERE id = $1",
        )
        .bind(links[&5][0].2)
        .fetch_one(&t.pool)
        .await
        .expect("device");
    assert_eq!(
        (
            kind.as_str(),
            name.as_deref(),
            size.as_deref(),
            label.as_deref()
        ),
        (
            "device",
            Some("Test Syringe"),
            Some("10 ML"),
            Some("Test Syringe")
        )
    );
    let (kind, name): (String, Option<String>) =
        sqlx::query_as("SELECT product_kind::text, name FROM products WHERE id = $1")
            .bind(links[&6][0].2)
            .fetch_one(&t.pool)
            .await
            .expect("other");
    assert_eq!(
        (kind.as_str(), name.as_deref()),
        ("other", Some("Test Toothpaste"))
    );

    for (action, expected) in [
        ("catalogue.ingredient.created", 3),
        ("catalogue.formulation.created", 3),
        ("catalogue.product.created", 6),
        ("imports.run.drafted", 1),
    ] {
        assert_eq!(
            t.count(&format!(
                "SELECT count(*) FROM audit_events WHERE organization_id = $1 AND action = '{action}'"
            ))
            .await,
            expected,
            "{action}"
        );
    }
    assert_eq!(
        t.count("SELECT count(*) FROM catalogue_duplicate_flags WHERE organization_id = $1")
            .await,
        0,
        "linked rows are not drafted twice, so nothing is flagged"
    );
    assert!(
        matches!(t.draft(&drafted).await, Err(AppError::InvalidState(_))),
        "drafts are made once per run"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_approved_record_is_linked_and_an_inactive_one_is_not(pool: PgPool) {
    let t = Drafting::new(pool).await;
    t.mappings().await;
    let synthol = t.ingredient("Synthol").await;
    let testine = t.ingredient("Testine").await;
    t.approve(CatalogueEntity::Ingredient, synthol).await;
    t.approve(CatalogueEntity::Ingredient, testine).await;
    // Two formulations of one identity (flagged as duplicates): the newer one approved.
    let older = t.formulation(synthol, "10").await;
    let approved = t.formulation(synthol, "10").await;
    let flags = t
        .store
        .list_duplicate_flags(
            t.org,
            RecordRef::new(CatalogueEntity::Formulation, approved),
        )
        .await
        .expect("flags");
    assert_eq!(flags.len(), 1);
    t.store
        .resolve_duplicate_flag(
            &t.meta_of(t.checker, None),
            flags[0].id,
            flags[0].version,
            &FlagResolution {
                actor: t.checker,
                resolution: DuplicateResolution::NotDuplicate,
                note: None,
            },
        )
        .await
        .expect("resolved");
    t.approve(CatalogueEntity::Formulation, approved).await;
    // Testine 5 mg was approved, then withdrawn.
    let withdrawn = t.formulation(testine, "5").await;
    t.approve(CatalogueEntity::Formulation, withdrawn).await;
    t.step(
        t.checker,
        CatalogueEntity::Formulation,
        withdrawn,
        ReviewAction::Deactivate,
    )
    .await;

    let run = t
        .parsed(
            ImportKind::CatalogueList,
            b"Product,Generic Name,Strength Value,Strength Unit,Dosage Form
Synthol 10mg Tabs,Synthol,10,MG,Tablet
Testine 5mg Tabs,Testine,5,MG,Tablet
",
        )
        .await;
    t.draft(&run).await.expect("drafted");
    let links = t.row_links(&run).await;
    assert_ne!(older, approved);
    assert_eq!(
        (links[&1][1].2, links[&1][1].3),
        (approved, true),
        "the approved twin, not the older draft"
    );
    let fresh = links[&2][1].2;
    assert!(
        !links[&2][1].3 && fresh != withdrawn,
        "a withdrawn formulation is not reused"
    );
    let flagged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM catalogue_duplicate_flags
         WHERE entity_id = $1 AND candidate_id = $2",
    )
    .bind(fresh)
    .bind(withdrawn)
    .fetch_one(&t.pool)
    .await
    .expect("flags");
    assert_eq!(
        flagged, 1,
        "the new draft is flagged against the withdrawn one"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_later_product_list_drafts_only_what_is_new(pool: PgPool) {
    let t = Drafting::new(pool).await;
    t.mappings().await;
    let first = t.parsed(ImportKind::CatalogueList, PRODUCTS).await;
    t.draft(&first).await.expect("drafted");
    let before = t.row_links(&first).await;

    let next = t
        .parsed(
            ImportKind::CatalogueList,
            b"Product,Generic Name,Strength Value,Strength Unit,Dosage Form
Synthol 10mg Tabs,Synthol,10,MG,Tablet
Synthol 10mg Tabs,Synthol,20,MG,Tablet
Test Syringe,,10,ML,Medical Supply / Device
Test Syringe,,20,ML,Medical Supply / Device
",
        )
        .await;
    let drafted = t.draft(&next).await.expect("drafted");
    assert_eq!(
        drafted.draft_summary.expect("summary"),
        DraftSummary {
            drafted: 2,
            linked: 2,
            in_review: 0,
            created: counts(&[("formulation", 1), ("product", 2)]),
        },
        "a new strength is a new formulation and product; a new size a new device"
    );
    let after = t.row_links(&next).await;
    assert_eq!(ids(&after[&1]), ids(&before[&1]));
    assert_eq!(ids(&after[&3]), ids(&before[&5]));
    assert_eq!(after[&2][0].2, before[&1][0].2, "the same ingredient");
    assert_ne!(after[&2][1].2, before[&1][1].2);
}

impl Drafting {
    async fn batch(
        &self,
        user: UserId,
        run: &ImportRun,
        action: BatchAction,
    ) -> Result<BatchReview, AppError> {
        let kind = match action {
            BatchAction::Submit => ImportStepKind::Submit,
            BatchAction::Approve => ImportStepKind::Approve,
        };
        let done = self
            .run_import_step(&self.meta_of(user, None), run, kind)
            .await?;
        Ok(serde_json::from_value(done.result.expect("result")).expect("a batch review"))
    }

    async fn status(&self, table: &str, id: Uuid) -> String {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT status::text FROM {table} WHERE id = $1"
        )))
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .expect("status")
    }
}

/// (kind, code) of what a batch left out, in the order tried.
fn left_out(review: &BatchReview) -> Vec<(&str, &str)> {
    review
        .left_out
        .iter()
        .map(|l| (l.entity.as_str(), l.code.as_str()))
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_second_steward_approves_a_run_parents_first(pool: PgPool) {
    let t = Drafting::new(pool).await;
    t.mappings().await;
    // Made by hand and still a draft: the import links it but does not review it.
    let existine = t.ingredient("Existine").await;
    let run = t.parsed(ImportKind::CatalogueList, PRODUCTS).await;
    let run = t.draft(&run).await.expect("drafted");
    let links = t.row_links(&run).await;

    // Nothing is approved before it is submitted.
    let early = t
        .batch(t.checker, &run, BatchAction::Approve)
        .await
        .expect("tried");
    assert!(early.reviewed.is_empty());
    assert_eq!(early.left_out.len(), 11);
    assert!(early.left_out.iter().all(|l| l.code == "INVALID_STATE"));

    let submitted = t
        .batch(t.maker, &run, BatchAction::Submit)
        .await
        .expect("submitted");
    assert_eq!(
        submitted.reviewed,
        counts(&[("formulation", 3), ("ingredient", 2), ("product", 6)])
    );
    assert_eq!((submitted.already, submitted.left_out.len()), (0, 0));
    assert_eq!(
        t.status("ingredients", existine).await,
        "draft",
        "a linked record is not the run's to submit"
    );

    // The maker cannot approve what they drafted and submitted.
    let own = t
        .batch(t.maker, &run, BatchAction::Approve)
        .await
        .expect("tried");
    assert!(own.reviewed.is_empty());
    assert!(own.left_out.iter().all(|l| l.code == "SELF_APPROVAL"));

    let approved = t
        .batch(t.checker, &run, BatchAction::Approve)
        .await
        .expect("approved");
    assert_eq!(
        approved.reviewed,
        counts(&[("formulation", 2), ("ingredient", 2), ("product", 5)]),
        "ingredients, then formulations, then products in one batch"
    );
    assert_eq!(
        left_out(&approved),
        [
            ("formulation", "INCOMPLETE_RECORD"),
            ("product", "INCOMPLETE_RECORD")
        ],
        "Existine is not approved, so its formulation waits, and so does its product"
    );
    assert_eq!(approved.left_out[0].record_id, links[&8][1].2);
    assert_eq!(approved.left_out[1].record_id, links[&8][2].2);
    let (status, approver): (String, Option<Uuid>) =
        sqlx::query_as("SELECT status::text, approved_by FROM products WHERE id = $1")
            .bind(links[&3][3].2)
            .fetch_one(&t.pool)
            .await
            .expect("product");
    assert_eq!(
        (status.as_str(), approver),
        ("approved", Some(t.checker.as_uuid()))
    );
    assert_eq!(t.status("formulations", links[&8][1].2).await, "in_review");

    // Once Existine is approved by hand, the next batch finishes the run.
    t.step(
        t.maker,
        CatalogueEntity::Ingredient,
        existine,
        ReviewAction::Submit,
    )
    .await;
    t.step(
        t.checker,
        CatalogueEntity::Ingredient,
        existine,
        ReviewAction::Approve,
    )
    .await;
    let rest = t
        .batch(t.checker, &run, BatchAction::Approve)
        .await
        .expect("approved");
    assert_eq!(rest.reviewed, counts(&[("formulation", 1), ("product", 1)]));
    assert_eq!((rest.already, rest.left_out.len()), (9, 0));

    for (action, expected) in [
        ("catalogue.product.submitted", 6),
        ("catalogue.product.approved", 6),
        ("catalogue.formulation.approved", 3),
        ("imports.run.submitted", 1),
        ("imports.run.approved", 4),
    ] {
        assert_eq!(
            t.count(&format!(
                "SELECT count(*) FROM audit_events WHERE organization_id = $1 AND action = '{action}'"
            ))
            .await,
            expected,
            "{action}"
        );
    }
    let again = t
        .batch(t.maker, &run, BatchAction::Submit)
        .await
        .expect("submitted");
    assert_eq!((again.reviewed.len(), again.already), (0, 11));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_record_with_an_open_duplicate_flag_is_left_out(pool: PgPool) {
    let t = Drafting::new(pool).await;
    t.mappings().await;
    let testine = t.ingredient("Testine").await;
    t.approve(CatalogueEntity::Ingredient, testine).await;
    let withdrawn = t.formulation(testine, "5").await;
    t.approve(CatalogueEntity::Formulation, withdrawn).await;
    t.step(
        t.checker,
        CatalogueEntity::Formulation,
        withdrawn,
        ReviewAction::Deactivate,
    )
    .await;
    let run = t
        .parsed(
            ImportKind::CatalogueList,
            b"Product,Generic Name,Strength Value,Strength Unit,Dosage Form\n\
Testine 5mg Tabs,Testine,5,MG,Tablet\n\
Test Toothpaste,,,,Toothpaste\n",
        )
        .await;
    let run = t.draft(&run).await.expect("drafted");
    t.batch(t.maker, &run, BatchAction::Submit)
        .await
        .expect("submitted");
    let approved = t
        .batch(t.checker, &run, BatchAction::Approve)
        .await
        .expect("approved");
    assert_eq!(approved.reviewed, counts(&[("product", 1)]));
    assert_eq!(
        left_out(&approved),
        [
            ("formulation", "DUPLICATE_UNRESOLVED"),
            ("product", "INCOMPLETE_RECORD")
        ],
        "the flagged formulation waits for a person, and its product with it"
    );
    assert!(approved.left_out[0].message.contains("duplicate"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_a_drafted_run_in_the_organization_is_reviewed_once_per_key(pool: PgPool) {
    let t = Drafting::new(pool).await;
    let run = t.parsed(ImportKind::ManufacturerList, MAKERS).await;
    assert!(matches!(
        t.batch(t.maker, &run, BatchAction::Submit).await,
        Err(AppError::InvalidState(_))
    ));
    let run = t.draft(&run).await.expect("drafted");
    let foreign = CommandMeta {
        organization_id: t.other_org,
        ..t.meta()
    };
    assert_eq!(
        t.store
            .request_step(&foreign, run.id, ImportStepKind::Submit, None)
            .await,
        Err(AppError::NotFound("import run"))
    );

    let keyed = t.meta_of(t.maker, Some("submit-1".into()));
    let asked = t
        .store
        .request_step(&keyed, run.id, ImportStepKind::Submit, None)
        .await
        .expect("asked");
    let again = t
        .store
        .request_step(&keyed, run.id, ImportStepKind::Submit, None)
        .await
        .expect("replayed");
    assert_eq!(again, asked, "the same key returns the same step");
    let first = t.store.run_step(asked.id).await.expect("ran");
    let review: BatchReview =
        serde_json::from_value(first.result.clone().expect("done")).expect("a batch review");
    assert_eq!(
        review.reviewed,
        counts(&[("manufacturer", 3)]),
        "M001 to M003; the rows in review drafted nothing"
    );
    let replay = t
        .store
        .request_step(&keyed, run.id, ImportStepKind::Submit, None)
        .await
        .expect("replayed");
    assert_eq!(replay, first, "a replay shows the step as it is now");
    assert_eq!(
        t.store.run_step(asked.id).await.expect("ran again"),
        first,
        "a job delivered twice runs the step once"
    );
    for action in ["imports.run.submit_requested", "imports.run.submitted"] {
        assert_eq!(
            t.count(&format!(
                "SELECT count(*) FROM audit_events WHERE organization_id = $1 AND action = '{action}'"
            ))
            .await,
            1,
            "{action}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_step_is_queued_as_a_job_and_runs_as_the_steward_who_asked(pool: PgPool) {
    let t = Drafting::new(pool).await;
    let run = t.parsed(ImportKind::ManufacturerList, MAKERS).await;
    let asked = t
        .store
        .request_step(
            &CommandMeta {
                request_id: Some("req-7".into()),
                actor: Actor::User {
                    user_id: t.maker,
                    session_id: Some("sess-1".into()),
                },
                ..t.meta()
            },
            run.id,
            ImportStepKind::Draft,
            Some(run.version),
        )
        .await
        .expect("asked");
    assert_eq!(
        (asked.step, asked.status, asked.requested_by),
        (ImportStepKind::Draft, ImportStepStatus::Queued, t.maker)
    );
    assert_eq!((asked.result.clone(), asked.error.clone()), (None, None));
    let (kind, payload, dedupe): (String, serde_json::Value, Option<String>) =
        sqlx::query_as("SELECT kind, payload, dedupe_key FROM jobs")
            .fetch_one(&t.pool)
            .await
            .expect("one job");
    assert_eq!(kind, "imports.run_step");
    assert_eq!(payload, serde_json::json!({"step_id": asked.id}));
    assert_eq!(dedupe, Some(format!("import_step:{}", asked.id)));
    assert_eq!(
        t.store
            .get_run(t.org, run.id)
            .await
            .expect("read")
            .expect("run")
            .status,
        ImportRunStatus::Parsed,
        "nothing drafted until the worker runs the step"
    );

    // One step at a time per run.
    let checker = t.meta_of(t.checker, None);
    match t
        .store
        .request_step(&checker, run.id, ImportStepKind::Draft, Some(run.version))
        .await
    {
        Err(AppError::Precondition { code, .. }) => assert_eq!(code, "STEP_IN_PROGRESS"),
        other => panic!("{other:?}"),
    }

    let done = t.store.run_step(asked.id).await.expect("ran");
    assert_eq!(done.status, ImportStepStatus::Done);
    assert!(done.finished_at.is_some());
    let summary: DraftSummary =
        serde_json::from_value(done.result.clone().expect("result")).expect("a draft summary");
    assert_eq!(summary.drafted, 3);
    // The drafts, and the audit, are the steward's: the worker acted as them.
    let makers: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT created_by FROM manufacturers WHERE organization_id = $1",
    )
    .bind(t.org.as_uuid())
    .fetch_all(&t.pool)
    .await
    .expect("makers");
    assert_eq!(makers, vec![t.maker.as_uuid()]);
    let (actor, session, request): (Option<Uuid>, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT actor_user_id, session_id, request_id FROM audit_events
             WHERE organization_id = $1 AND action = 'imports.run.drafted'",
    )
    .bind(t.org.as_uuid())
    .fetch_one(&t.pool)
    .await
    .expect("audit");
    assert_eq!(
        (actor, session.as_deref(), request.as_deref()),
        (Some(t.maker.as_uuid()), Some("sess-1"), Some("req-7"))
    );
    assert_eq!(
        t.store
            .get_step(t.org, run.id, asked.id)
            .await
            .expect("read"),
        Some(done.clone())
    );
    assert_eq!(
        t.store
            .get_step(t.other_org, run.id, asked.id)
            .await
            .expect("read"),
        None,
        "another organization's step is not found"
    );
    let steps = t
        .store
        .list_steps(
            t.org,
            run.id,
            medina_application::context::Page::new(None, None).expect("page"),
        )
        .await
        .expect("listed");
    assert_eq!(steps.items, vec![done]);
    assert_eq!(
        t.store
            .list_steps(
                t.other_org,
                run.id,
                medina_application::context::Page::new(None, None).expect("page")
            )
            .await,
        Err(AppError::NotFound("import run"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_step_refused_when_it_runs_is_kept_failed_and_frees_the_run(pool: PgPool) {
    let t = Drafting::new(pool).await;
    let run = t.parsed(ImportKind::ManufacturerList, MAKERS).await;
    let asked = t
        .store
        .request_step(&t.meta(), run.id, ImportStepKind::Draft, Some(run.version))
        .await
        .expect("asked");
    // The run changes between the request and the worker.
    let reparsed = t.parse_again(&run).await.expect("parsed again");
    let failed = t.store.run_step(asked.id).await.expect("ran");
    assert_eq!(failed.status, ImportStepStatus::Failed);
    assert_eq!(
        failed.error.as_ref().map(|e| e.code.as_str()),
        Some("VERSION_CONFLICT")
    );
    assert!(failed.finished_at.is_some() && failed.result.is_none());
    assert_eq!(
        t.count("SELECT count(*) FROM manufacturers WHERE organization_id = $1")
            .await,
        0,
        "nothing drafted"
    );
    assert_eq!(
        t.store
            .fail_step(
                asked.id,
                &StepError {
                    code: "INTERNAL".into(),
                    message: "late".into(),
                }
            )
            .await
            .expect("read"),
        failed,
        "a finished step is not failed again"
    );

    // The run is free: a new request with the current version is drafted.
    t.draft(&reparsed).await.expect("drafted");

    // A step the job gave up on is failed, freeing the run too.
    let drafted = t
        .store
        .get_run(t.org, run.id)
        .await
        .expect("read")
        .expect("run");
    let asked = t
        .store
        .request_step(&t.meta(), drafted.id, ImportStepKind::Submit, None)
        .await
        .expect("asked");
    let error = StepError {
        code: "INTERNAL".into(),
        message: "the step could not be run".into(),
    };
    let gave_up = t.store.fail_step(asked.id, &error).await.expect("failed");
    assert_eq!(
        (gave_up.status, gave_up.error),
        (ImportStepStatus::Failed, Some(error))
    );
    assert_eq!(
        t.store.run_step(asked.id).await.expect("read").status,
        ImportStepStatus::Failed,
        "a failed step is not run"
    );
    t.batch(t.maker, &drafted, BatchAction::Submit)
        .await
        .expect("asked again");

    // Steps are evidence: kept, and fixed once finished.
    for sql in [
        "UPDATE import_steps SET error_message = 'changed' WHERE status = 'failed'",
        "DELETE FROM import_steps",
    ] {
        assert!(sqlx::query(sql).execute(&t.pool).await.is_err(), "{sql}");
    }
}
