//! Drafting catalogue records from an import against Postgres (increment 2d.R4a, ADR 0011).
//! Synthetic files only: the client's lists are confidential and never used in tests.

use medina_application::AppError;
use medina_application::catalogue::{CatalogueInput, ManufacturerInput};
use medina_application::context::{Actor, CommandMeta};
use medina_application::imports::read_csv;
use medina_application::ports::catalogue::{CatalogueRecord, CatalogueStore};
use medina_application::ports::imports::{
    DraftSummary, ImportKind, ImportRun, ImportRunStatus, ImportStore,
};
use medina_domain::catalogue::lifecycle::CatalogueStatus;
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
}

impl Drafting {
    async fn new(pool: PgPool) -> Self {
        let world = World::new(pool.clone()).await;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $2)")
            .bind(id)
            .bind("maker@example.test")
            .execute(&pool)
            .await
            .expect("test setup query");
        Self {
            pool,
            store: world.directory.clone(),
            org: world.org.id,
            other_org: world.other_org.id,
            maker: UserId::from_uuid(id),
        }
    }

    fn meta(&self) -> CommandMeta {
        CommandMeta {
            organization_id: self.org,
            actor: Actor::User {
                user_id: self.maker,
                session_id: None,
            },
            request_id: None,
            idempotency: None,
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

    async fn draft(&self, run: &ImportRun) -> Result<ImportRun, AppError> {
        self.store
            .draft_run(&self.meta(), run.id, run.version)
            .await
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
            in_review: 3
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
            in_review: 0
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
        t.store.draft_run(&foreign, parsed.id, parsed.version).await,
        Err(AppError::NotFound("import run"))
    );

    let products = t
        .parsed(
            ImportKind::CatalogueList,
            b"Product,Generic Name,Strength Value,Strength Unit,Dosage Form\nX,Y,1,MG,Tablet\n",
        )
        .await;
    assert!(
        matches!(t.draft(&products).await, Err(AppError::InvalidState(_))),
        "products are drafted in 2d.R4b"
    );
    assert_eq!(
        t.count("SELECT count(*) FROM manufacturers WHERE organization_id = $1")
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
