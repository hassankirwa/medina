//! Dosage-form mappings and parsing against Postgres (increment 2d.R3, ADR 0011). Synthetic
//! files only: the client's product list is confidential and never used in tests.

use medina_application::AppError;
use medina_application::context::{Actor, CommandMeta, IdempotencyKey, Page};
use medina_application::imports::{FormMappingInput, read_csv};
use medina_application::ports::imports::{
    FormMapping, FormMappingAction, FormMappingStatus, ImportKind, ImportRun, ImportRunStatus,
    ImportStore, RowPage, StagedRow, UnmappedForm,
};
use medina_domain::catalogue::list_import::{Candidate, ReviewReason};
use medina_domain::shared::ids::{OrganizationId, UserId};
use medina_e2e::World;
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;
use uuid::Uuid;

/// Same columns as the client's list; every value made up.
const LIST: &[u8] =
    b"Product / SKU,generic_name (INN),strength_value,strength_unit,dosage_form,who_atc_code\r\n\
Synthol 10mg Tabs,Synthol,10,MG,Tablet,X01XX01\r\n\
SYNTHOL 20MG,Synthol,20,MG,TABLET,X01XX01\r\n\
Synthol SR 10mg,Synthol,10,MG,Tablet,X01XX01\r\n\
Combo Tabs,Synthol + Testine,500,MG,Tablet,X01XX02\r\n\
Testine Caps,Testine,5,MG,Capsule,X02XX01\r\n\
Test Gloves,N/A,N/A,N/A,Medical Supply / Device,N/A\r\n\
Test Syringe,N/A,10,ML,Medical Supply / Device,N/A\r\n";

struct Parsing {
    pool: PgPool,
    store: PgDirectory,
    org: OrganizationId,
    other_org: OrganizationId,
    maker: UserId,
    checker: UserId,
}

impl Parsing {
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

    fn meta(&self, user: UserId, key: Option<&str>) -> CommandMeta {
        CommandMeta {
            organization_id: self.org,
            actor: Actor::User {
                user_id: user,
                session_id: None,
            },
            request_id: None,
            idempotency: key.map(|k| IdempotencyKey {
                key: k.to_owned(),
                request_hash: "a".repeat(64),
            }),
        }
    }

    async fn propose(
        &self,
        wording: &str,
        outcome: &str,
        medicine: Option<[&str; 3]>,
    ) -> FormMapping {
        self.try_propose(wording, outcome, medicine, None)
            .await
            .expect("proposed")
    }

    async fn try_propose(
        &self,
        wording: &str,
        outcome: &str,
        medicine: Option<[&str; 3]>,
        key: Option<&str>,
    ) -> Result<FormMapping, AppError> {
        let input = FormMappingInput {
            wording: wording.into(),
            outcome: outcome.into(),
            dosage_form: medicine.map(|m| m[0].into()),
            route: medicine.map(|m| m[1].into()),
            release_type: medicine.map(|m| m[2].into()),
        };
        self.store
            .propose_form_mapping(&self.meta(self.maker, key), &input.validate()?)
            .await
    }

    async fn review(
        &self,
        user: UserId,
        mapping: &FormMapping,
        action: FormMappingAction,
    ) -> Result<FormMapping, AppError> {
        self.store
            .review_form_mapping(&self.meta(user, None), mapping.id, mapping.version, action)
            .await
    }

    async fn approved(
        &self,
        wording: &str,
        outcome: &str,
        medicine: Option<[&str; 3]>,
    ) -> FormMapping {
        let proposed = self.propose(wording, outcome, medicine).await;
        self.review(self.checker, &proposed, FormMappingAction::Approve)
            .await
            .expect("approved")
    }

    async fn staged(&self, bytes: &[u8]) -> ImportRun {
        let file = read_csv(ImportKind::CatalogueList, "list.csv", bytes).expect("readable");
        self.store
            .stage(&self.meta(self.maker, None), &file)
            .await
            .expect("staged")
            .run
    }

    async fn parse(&self, run: &ImportRun) -> Result<ImportRun, AppError> {
        self.store
            .parse_run(&self.meta(self.maker, None), run.id, run.version)
            .await
    }

    async fn rows(&self, run: &ImportRun, reason: Option<ReviewReason>) -> Vec<StagedRow> {
        self.store
            .list_rows(
                self.org,
                run.id,
                RowPage {
                    limit: 200,
                    after: None,
                    reason,
                },
            )
            .await
            .expect("rows")
            .expect("run")
            .items
    }

    async fn audit(&self, action: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM audit_events WHERE organization_id = $1 AND action = $2",
        )
        .bind(self.org.as_uuid())
        .bind(action)
        .fetch_one(&self.pool)
        .await
        .expect("count")
    }
}

const TABLET: Option<[&str; 3]> = Some(["tablet", "oral", "immediate"]);

fn reasons(row: &StagedRow) -> Vec<ReviewReason> {
    row.result.as_ref().expect("parsed").reasons.clone()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_second_person_approves_a_mapping(pool: PgPool) {
    let t = Parsing::new(pool).await;
    let proposed = t.propose("Tablet", "medicine", TABLET).await;
    assert_eq!(proposed.status, FormMappingStatus::Proposed);
    assert_eq!(proposed.wording_key, "tablet");
    assert_eq!(proposed.created_by, t.maker);

    assert_eq!(
        t.review(t.maker, &proposed, FormMappingAction::Approve)
            .await,
        Err(AppError::SelfApproval)
    );
    let approved = t
        .review(t.checker, &proposed, FormMappingAction::Approve)
        .await
        .expect("approved");
    assert_eq!(approved.status, FormMappingStatus::Approved);
    assert_eq!(approved.approved_by, Some(t.checker));
    assert_eq!(approved.version, 2);
    assert_eq!(
        t.review(t.checker, &proposed, FormMappingAction::Retire)
            .await,
        Err(AppError::VersionConflict),
        "a stale version is refused"
    );
    assert_eq!(t.audit("imports.form_mapping.proposed").await, 1);
    assert_eq!(t.audit("imports.form_mapping.approved").await, 1);

    let page = Page::new(None, None).expect("page");
    let listed = t
        .store
        .list_form_mappings(t.org, &[FormMappingStatus::Approved], page)
        .await
        .expect("list");
    assert_eq!(listed.items, std::slice::from_ref(&approved));
    assert!(
        t.store
            .list_form_mappings(t.org, &[FormMappingStatus::Proposed], page)
            .await
            .expect("list")
            .items
            .is_empty()
    );
    assert!(
        t.store
            .list_form_mappings(t.other_org, FormMappingStatus::ALL, page)
            .await
            .expect("list")
            .items
            .is_empty(),
        "another organization sees none"
    );
    let foreign = CommandMeta {
        organization_id: t.other_org,
        ..t.meta(t.checker, None)
    };
    assert_eq!(
        t.store
            .review_form_mapping(
                &foreign,
                approved.id,
                approved.version,
                FormMappingAction::Retire
            )
            .await,
        Err(AppError::NotFound("form mapping"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn one_live_mapping_per_wording_and_proposals_replay_by_key(pool: PgPool) {
    let t = Parsing::new(pool).await;
    let first = t
        .try_propose("Tablet", "medicine", TABLET, Some("k1"))
        .await
        .expect("proposed");
    let replay = t
        .try_propose("Tablet", "medicine", TABLET, Some("k1"))
        .await
        .expect("replayed");
    assert_eq!(replay, first);
    assert_eq!(t.audit("imports.form_mapping.proposed").await, 1);

    // Another spelling of the same wording is the same wording.
    match t.try_propose(" TABLET. ", "device", None, None).await {
        Err(AppError::Duplicate { code, .. }) => assert_eq!(code, "FORM_MAPPING_EXISTS"),
        other => panic!("{other:?}"),
    }
    let retired = t
        .review(t.maker, &first, FormMappingAction::Retire)
        .await
        .expect("a proposer may withdraw");
    assert_eq!(retired.status, FormMappingStatus::Retired);
    assert!(matches!(
        t.review(t.checker, &retired, FormMappingAction::Approve)
            .await,
        Err(AppError::InvalidState(_))
    ));
    let again = t.propose("TABLET", "review", None).await;
    assert_ne!(again.id, first.id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn parsing_reads_rows_with_approved_mappings_only(pool: PgPool) {
    let t = Parsing::new(pool).await;
    t.approved("Tablet", "medicine", TABLET).await;
    t.approved("Medical Supply / Device", "device", None).await;
    t.propose(
        "Capsule",
        "medicine",
        Some(["capsule", "oral", "immediate"]),
    )
    .await;
    let run = t.staged(LIST).await;
    assert_eq!(run.status, ImportRunStatus::Staged);
    assert!(run.parse_summary.is_none());
    assert!(t.rows(&run, None).await.iter().all(|r| r.result.is_none()));

    let parsed = t.parse(&run).await.expect("parsed");
    assert_eq!(parsed.status, ImportRunStatus::Parsed);
    assert_eq!(parsed.version, run.version + 1);
    let summary = parsed.parse_summary.clone().expect("summary");
    assert_eq!((summary.candidates, summary.in_review), (3, 4));
    assert_eq!(
        summary.unmapped_forms,
        [UnmappedForm {
            wording: "Capsule".into(),
            rows: 1
        }],
        "a proposed mapping is not used"
    );
    assert_eq!(
        t.store.get_run(t.org, run.id).await.expect("get"),
        Some(parsed.clone())
    );

    let rows = t.rows(&run, None).await;
    let kinds: Vec<&str> = rows
        .iter()
        .map(|r| match &r.result.as_ref().expect("parsed").candidate {
            Some(Candidate::Medicine { .. }) => "medicine",
            Some(Candidate::Device { .. }) => "device",
            Some(Candidate::Other { .. }) => "other",
            Some(Candidate::Manufacturer { .. }) => "manufacturer",
            Some(Candidate::Item(_)) => "item",
            None => "review",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "medicine", "medicine", "review", "review", "review", "review", "device"
        ]
    );
    assert_eq!(reasons(&rows[2]), [ReviewReason::ReleaseTypeInName]);
    assert_eq!(reasons(&rows[3]), [ReviewReason::StrengthCountMismatch]);
    assert_eq!(reasons(&rows[4]), [ReviewReason::FormUnmapped]);
    assert_eq!(reasons(&rows[5]), [ReviewReason::DeviceAttributesMissing]);
    assert_eq!(
        rows[0].cells[0], "Synthol 10mg Tabs",
        "raw cells are untouched"
    );

    let unmapped = t.rows(&run, Some(ReviewReason::FormUnmapped)).await;
    assert_eq!(
        unmapped.iter().map(|r| r.row_number).collect::<Vec<_>>(),
        [5]
    );
    assert_eq!(t.audit("imports.run.parsed").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn parsing_again_after_more_approvals_replaces_the_results(pool: PgPool) {
    let t = Parsing::new(pool).await;
    t.approved("Tablet", "medicine", TABLET).await;
    let run = t.staged(LIST).await;
    let first = t.parse(&run).await.expect("parsed");
    assert_eq!(first.parse_summary.as_ref().expect("summary").candidates, 2);
    assert_eq!(
        t.parse(&run).await,
        Err(AppError::VersionConflict),
        "parsing takes the run's current version"
    );

    t.approved(
        "Capsule",
        "medicine",
        Some(["capsule", "oral", "immediate"]),
    )
    .await;
    t.approved("Medical Supply / Device", "review", None).await;
    let second = t.parse(&first).await.expect("parsed again");
    let summary = second.parse_summary.expect("summary");
    assert_eq!((summary.candidates, summary.in_review), (3, 4));
    assert!(summary.unmapped_forms.is_empty());
    assert_eq!(summary.reasons.get("form_needs_review"), Some(&2));
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM import_row_results WHERE run_id = $1")
            .bind(run.id.as_uuid())
            .fetch_one(&t.pool)
            .await
            .expect("count");
    assert_eq!(count, 7, "one result per row, replaced");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_drafted_run_or_another_organizations_run_is_not_parsed(pool: PgPool) {
    let t = Parsing::new(pool).await;
    let run = t.staged(LIST).await;
    let parsed = t.parse(&run).await.expect("parsed");
    let foreign = CommandMeta {
        organization_id: t.other_org,
        ..t.meta(t.maker, None)
    };
    assert_eq!(
        t.store.parse_run(&foreign, run.id, parsed.version).await,
        Err(AppError::NotFound("import run"))
    );

    sqlx::query("UPDATE import_runs SET status = 'drafted', version = version + 1 WHERE id = $1")
        .bind(run.id.as_uuid())
        .execute(&t.pool)
        .await
        .expect("drafted");
    let drafted = t
        .store
        .get_run(t.org, run.id)
        .await
        .expect("get")
        .expect("run");
    assert!(matches!(
        t.parse(&drafted).await,
        Err(AppError::InvalidState(_))
    ));
    assert_eq!(
        refused_by(
            sqlx::query("DELETE FROM import_row_results WHERE run_id = $1")
                .bind(run.id.as_uuid())
                .execute(&t.pool)
                .await
                .map(|_| ())
        ),
        "import_row_results_drafted",
        "results that drafts came from are fixed"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_list_missing_columns_is_refused_and_nothing_changes(pool: PgPool) {
    let t = Parsing::new(pool).await;
    let run = t.staged(b"Name,Form\nSynthol,Tablet\n").await;
    match t.parse(&run).await {
        Err(AppError::Precondition { code, .. }) => assert_eq!(code, "MISSING_COLUMNS"),
        other => panic!("{other:?}"),
    }
    let same = t
        .store
        .get_run(t.org, run.id)
        .await
        .expect("get")
        .expect("run");
    assert_eq!(same, run);
}

// -- database guards --------------------------------------------------------------

fn refused_by(result: Result<(), sqlx::Error>) -> String {
    match result {
        Ok(()) => panic!("database must refuse"),
        Err(e) => e
            .as_database_error()
            .and_then(|d| d.constraint().map(str::to_owned))
            .unwrap_or_else(|| panic!("refused without a constraint name: {e}")),
    }
}

async fn exec(pool: &PgPool, sql: &str, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(id)
        .execute(pool)
        .await
        .map(|_| ())
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_mappings_meaning_and_review_are_guarded(pool: PgPool) {
    let t = Parsing::new(pool).await;
    let proposed = t.propose("Tablet", "medicine", TABLET).await.id.as_uuid();
    let p = &t.pool;
    for sql in [
        "UPDATE import_form_mappings SET dosage_form = 'capsule' WHERE id = $1",
        "UPDATE import_form_mappings SET wording_key = 'capsule' WHERE id = $1",
        "UPDATE import_form_mappings SET created_by = approved_by WHERE id = $1",
    ] {
        assert!(
            matches!(
                refused_by(exec(p, sql, proposed).await).as_str(),
                "import_form_mappings_fixed" | "import_form_mappings_four_eyes"
            ),
            "{sql}"
        );
    }
    assert_eq!(
        refused_by(
            exec(
                p,
                "UPDATE import_form_mappings SET status = 'approved', approved_by = created_by,
                 approved_at = now() WHERE id = $1",
                proposed
            )
            .await
        ),
        "import_form_mappings_four_eyes"
    );
    assert_eq!(
        refused_by(
            exec(
                p,
                "UPDATE import_form_mappings SET status = 'approved' WHERE id = $1",
                proposed
            )
            .await
        ),
        "import_form_mappings_approval",
        "approved needs an approver"
    );
    assert_eq!(
        refused_by(
            exec(
                p,
                "DELETE FROM import_form_mappings WHERE id = $1",
                proposed
            )
            .await
        ),
        "import_form_mappings_kept"
    );
    exec(
        p,
        "UPDATE import_form_mappings SET status = 'retired', retired_by = created_by,
         retired_at = now() WHERE id = $1",
        proposed,
    )
    .await
    .expect("retired");
    assert_eq!(
        refused_by(
            exec(
                p,
                "UPDATE import_form_mappings SET status = 'proposed', retired_by = NULL,
                 retired_at = NULL WHERE id = $1",
                proposed
            )
            .await
        ),
        "import_form_mappings_transition"
    );

    // A medicine needs all three; nothing else has any.
    let insert = |outcome: &'static str, form: Option<&'static str>| {
        let pool = t.pool.clone();
        let org = t.org.as_uuid();
        let user = t.maker.as_uuid();
        async move {
            sqlx::query(
                "INSERT INTO import_form_mappings
                    (id, organization_id, wording_key, wording, outcome, dosage_form, route,
                     release_type, created_by)
                 VALUES ($1, $2, 'gel', 'Gel', $3::form_mapping_outcome, $4::dosage_form,
                         'topical', 'not_applicable', $5)",
            )
            .bind(Uuid::now_v7())
            .bind(org)
            .bind(outcome)
            .bind(form)
            .bind(user)
            .execute(&pool)
            .await
            .map(|_| ())
        }
    };
    assert_eq!(
        refused_by(insert("medicine", None).await),
        "import_form_mappings_medicine_fields"
    );
    assert_eq!(
        refused_by(insert("device", Some("gel")).await),
        "import_form_mappings_medicine_fields"
    );
    insert("medicine", Some("gel")).await.expect("sound row");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_row_result_is_a_candidate_or_reasons(pool: PgPool) {
    let t = Parsing::new(pool).await;
    let run = t.staged(LIST).await;
    let write = |candidate: Option<&'static str>, reasons: &'static [&'static str]| {
        let pool = t.pool.clone();
        let org = t.org.as_uuid();
        let run = run.id.as_uuid();
        async move {
            sqlx::query(
                "INSERT INTO import_row_results (organization_id, run_id, row_number, candidate, reasons)
                 VALUES ($1, $2, 1, $3::jsonb, $4)",
            )
            .bind(org)
            .bind(run)
            .bind(candidate)
            .bind(reasons)
            .execute(&pool)
            .await
            .map(|_| ())
        }
    };
    assert_eq!(
        refused_by(write(None, &[]).await),
        "import_row_results_one_outcome"
    );
    assert_eq!(
        refused_by(write(Some("{\"kind\":\"other\"}"), &["blank_row"]).await),
        "import_row_results_one_outcome"
    );
    write(None, &["blank_row"]).await.expect("sound row");
}
