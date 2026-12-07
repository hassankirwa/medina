//! Import staging against Postgres (increment 2d.R2, ADR 0011). Synthetic files only: the
//! client's product list is confidential and never used in tests.

use medina_application::context::{Actor, CommandMeta, Page};
use medina_application::imports::read_csv;
use medina_application::ports::imports::{
    ImportKind, ImportRunStatus, ImportStore, NewImportRun, RowPage, Staged,
};
use medina_domain::shared::ids::{OrganizationId, UserId};
use medina_e2e::World;
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;
use uuid::Uuid;

const LIST: &[u8] =
    b"Name,Generic,Form\r\nSynthetic Tab 10mg,Synthol,Tablet\r\n\"Mixture, 100ml\",Synthol,Syrup\r\nTest Gloves,N/A,\r\n";

struct Imports {
    pool: PgPool,
    store: PgDirectory,
    org: OrganizationId,
    other_org: OrganizationId,
    editor: UserId,
}

impl Imports {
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
            editor: UserId::from_uuid(id),
        }
    }

    fn meta(&self, org: OrganizationId) -> CommandMeta {
        CommandMeta {
            organization_id: org,
            actor: Actor::User {
                user_id: self.editor,
                session_id: None,
            },
            request_id: Some("req-stage".into()),
            idempotency: None,
        }
    }

    async fn stage(&self, org: OrganizationId, name: &str, bytes: &[u8]) -> Staged {
        self.store
            .stage(&self.meta(org), &file(name, bytes))
            .await
            .expect("staged")
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .fetch_one(&self.pool)
            .await
            .expect("count")
    }
}

fn file(name: &str, bytes: &[u8]) -> NewImportRun {
    read_csv(ImportKind::CatalogueList, name, bytes).expect("readable synthetic file")
}

fn cells(row: &[&str]) -> Vec<String> {
    row.iter().map(|c| (*c).to_owned()).collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_staged_file_keeps_its_rows_and_one_audit_event(pool: PgPool) {
    let t = Imports::new(pool).await;
    let staged = t.stage(t.org, "list.csv", LIST).await;
    assert!(staged.created);
    let run = &staged.run;
    assert_eq!(run.kind, ImportKind::CatalogueList);
    assert_eq!(run.file_name, "list.csv");
    assert_eq!(run.sha256, file("list.csv", LIST).sha256);
    assert_eq!(run.size_bytes, i64::try_from(LIST.len()).expect("small"));
    assert_eq!(run.header, ["Name", "Generic", "Form"]);
    assert_eq!(run.row_count, 3);
    assert_eq!(run.status, ImportRunStatus::Staged);
    assert_eq!(run.created_by, t.editor);
    assert_eq!(
        t.store.get_run(t.org, run.id).await.expect("get").as_ref(),
        Some(run)
    );

    let rows = t
        .store
        .list_rows(
            t.org,
            run.id,
            RowPage {
                limit: 10,
                after: None,
                reason: None,
            },
        )
        .await
        .expect("rows")
        .expect("run found");
    let read: Vec<(i32, i32, Vec<String>)> = rows
        .items
        .into_iter()
        .map(|r| (r.row_number, r.line, r.cells))
        .collect();
    assert_eq!(
        read,
        [
            (1, 2, cells(&["Synthetic Tab 10mg", "Synthol", "Tablet"])),
            (2, 3, cells(&["Mixture, 100ml", "Synthol", "Syrup"])),
            (3, 4, cells(&["Test Gloves", "N/A", ""])),
        ]
    );
    assert_eq!(rows.next_after, None);

    let (action, object, request, changes): (String, Uuid, String, serde_json::Value) =
        sqlx::query_as(
            "SELECT action, object_id, request_id, changes FROM audit_events
             WHERE organization_id = $1 AND object_type = 'import_run'",
        )
        .bind(t.org.as_uuid())
        .fetch_one(&t.pool)
        .await
        .expect("one audit event");
    assert_eq!(action, "imports.run.staged");
    assert_eq!(object, run.id.as_uuid());
    assert_eq!(request, "req-stage");
    assert_eq!(changes["sha256"], run.sha256.as_str());
    assert_eq!(changes["row_count"], 3);
    assert_eq!(changes["kind"], "catalogue_list");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_same_file_again_returns_the_first_run_and_writes_nothing(pool: PgPool) {
    let t = Imports::new(pool).await;
    let first = t.stage(t.org, "list.csv", LIST).await;
    let again = t.stage(t.org, "list (copy).csv", LIST).await;
    assert!(!again.created);
    assert_eq!(again.run, first.run, "the first run, with its first name");
    assert_eq!(t.count("SELECT count(*) FROM import_runs").await, 1);
    assert_eq!(t.count("SELECT count(*) FROM import_rows").await, 3);
    assert_eq!(
        t.count("SELECT count(*) FROM audit_events WHERE object_type = 'import_run'")
            .await,
        1
    );

    // One changed byte is another file; another organization keeps its own run.
    let edited = t
        .stage(t.org, "list.csv", &[LIST, b"More,x,y\r\n"].concat())
        .await;
    assert!(edited.created);
    assert_ne!(edited.run.id, first.run.id);
    let theirs = t.stage(t.other_org, "list.csv", LIST).await;
    assert!(theirs.created);
    assert_ne!(theirs.run.id, first.run.id);
    assert_eq!(t.count("SELECT count(*) FROM import_runs").await, 3);
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_stages_of_one_file_make_one_run(pool: PgPool) {
    let t = Imports::new(pool).await;
    let tasks: Vec<_> = (0..4)
        .map(|_| {
            let store = t.store.clone();
            let meta = t.meta(t.org);
            tokio::spawn(async move { store.stage(&meta, &file("list.csv", LIST)).await })
        })
        .collect();
    let mut results = Vec::new();
    for task in tasks {
        results.push(task.await.expect("task").expect("staged"));
    }
    assert_eq!(results.iter().filter(|s| s.created).count(), 1);
    assert!(results.iter().all(|s| s.run.id == results[0].run.id));
    assert_eq!(t.count("SELECT count(*) FROM import_rows").await, 3);
    assert_eq!(
        t.count("SELECT count(*) FROM audit_events WHERE object_type = 'import_run'")
            .await,
        1
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn another_organization_finds_none_of_our_runs(pool: PgPool) {
    let t = Imports::new(pool).await;
    let ours = t.stage(t.org, "list.csv", LIST).await.run;
    assert_eq!(
        t.store.get_run(t.other_org, ours.id).await.expect("get"),
        None
    );
    assert_eq!(
        t.store
            .list_rows(
                t.other_org,
                ours.id,
                RowPage {
                    limit: 10,
                    after: None,
                    reason: None,
                }
            )
            .await
            .expect("rows"),
        None
    );
    let page = Page::new(None, None).expect("page");
    assert!(
        t.store
            .list_runs(t.other_org, page)
            .await
            .expect("list")
            .items
            .is_empty()
    );
    assert_eq!(
        t.store.list_runs(t.org, page).await.expect("list").items,
        [ours]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn runs_and_rows_page_in_order(pool: PgPool) {
    let t = Imports::new(pool).await;
    let mut body = String::from("Name\n");
    for n in 1..=5 {
        body.push_str(&format!("Synthetic {n}\n"));
    }
    let run = t.stage(t.org, "five.csv", body.as_bytes()).await.run;
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let page = t
            .store
            .list_rows(
                t.org,
                run.id,
                RowPage {
                    limit: 2,
                    after,
                    reason: None,
                },
            )
            .await
            .expect("rows")
            .expect("run");
        seen.extend(page.items.iter().map(|r| r.cells[0].clone()));
        match page.next_after {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(
        seen,
        (1..=5)
            .map(|n| format!("Synthetic {n}"))
            .collect::<Vec<_>>()
    );

    let older = t.stage(t.org, "list.csv", LIST).await.run;
    let newest_first = t
        .store
        .list_runs(t.org, Page::new(Some(1), None).expect("page"))
        .await
        .expect("list");
    assert_eq!(newest_first.items, [older]);
    let rest = t
        .store
        .list_runs(
            t.org,
            Page::new(Some(1), newest_first.next_cursor).expect("page"),
        )
        .await
        .expect("list");
    assert_eq!(rest.items, [run]);
    assert_eq!(rest.next_cursor, None);
}

// -- database guards --------------------------------------------------------------

async fn exec(pool: &PgPool, sql: &str, run: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(run)
        .execute(pool)
        .await
        .map(|_| ())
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
async fn staged_rows_and_files_cannot_be_changed(pool: PgPool) {
    let t = Imports::new(pool).await;
    let run = t.stage(t.org, "list.csv", LIST).await.run.id.as_uuid();
    let p = &t.pool;
    for sql in [
        "UPDATE import_rows SET raw_cells = '[\"x\"]' WHERE run_id = $1",
        "UPDATE import_rows SET line = line + 1 WHERE run_id = $1",
        "DELETE FROM import_rows WHERE run_id = $1",
    ] {
        assert_eq!(
            refused_by(exec(p, sql, run).await),
            "import_rows_append_only",
            "{sql}"
        );
    }
    for sql in [
        "UPDATE import_runs SET file_name = 'other.csv' WHERE id = $1",
        "UPDATE import_runs SET sha256 = repeat('0', 64) WHERE id = $1",
        "UPDATE import_runs SET header = '[\"Other\"]' WHERE id = $1",
        "UPDATE import_runs SET row_count = 2 WHERE id = $1",
        "UPDATE import_runs SET size_bytes = 1 WHERE id = $1",
        "UPDATE import_runs SET created_at = created_at - interval '1 day' WHERE id = $1",
    ] {
        assert_eq!(
            refused_by(exec(p, sql, run).await),
            "import_runs_file_fixed",
            "{sql}"
        );
    }
    assert_eq!(
        refused_by(exec(p, "DELETE FROM import_runs WHERE id = $1", run).await),
        "import_runs_kept"
    );

    // Status moves forward only.
    exec(
        p,
        "UPDATE import_runs SET status = 'parsed', version = version + 1 WHERE id = $1",
        run,
    )
    .await
    .expect("forward");
    assert_eq!(
        refused_by(
            exec(
                p,
                "UPDATE import_runs SET status = 'staged' WHERE id = $1",
                run
            )
            .await
        ),
        "import_runs_forward"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn run_columns_hold_only_sound_values(pool: PgPool) {
    let t = Imports::new(pool).await;
    let insert = |file_name: &'static str, sha: String, header: &'static str| {
        let pool = t.pool.clone();
        let org = t.org.as_uuid();
        let user = t.editor.as_uuid();
        async move {
            sqlx::query(
                "INSERT INTO import_runs
                    (id, organization_id, kind, file_name, sha256, size_bytes, header,
                     row_count, created_by)
                 VALUES ($1, $2, 'catalogue_list', $3, $4, 10, $5::jsonb, 1, $6)",
            )
            .bind(Uuid::now_v7())
            .bind(org)
            .bind(file_name)
            .bind(sha)
            .bind(header)
            .bind(user)
            .execute(&pool)
            .await
            .map(|_| ())
        }
    };
    let good = || "a".repeat(64);
    insert("ok.csv", good(), "[\"Name\"]")
        .await
        .expect("sound row");
    assert_eq!(
        refused_by(insert("lists/ok.csv", "b".repeat(64), "[\"Name\"]").await),
        "import_runs_file_name_check"
    );
    assert_eq!(
        refused_by(insert("ok.csv", "B".repeat(64), "[\"Name\"]").await),
        "import_runs_sha256_check"
    );
    assert_eq!(
        refused_by(insert("ok.csv", "c".repeat(64), "[]").await),
        "import_runs_header_check"
    );
    assert_eq!(
        refused_by(insert("again.csv", good(), "[\"Name\"]").await),
        "import_runs_organization_id_kind_sha256_key"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn catalogue_staff_hold_the_stage_permission(pool: PgPool) {
    let roles: Vec<String> = sqlx::query_scalar(
        "SELECT role_code FROM role_permissions WHERE permission_code = 'imports.stage'
         ORDER BY role_code",
    )
    .fetch_all(&pool)
    .await
    .expect("roles");
    // BD-46; and the super admin, who holds everything (BD-40).
    assert_eq!(
        roles,
        [
            "branch_manager",
            "procurement_officer",
            "super_admin",
            "warehouse_operator"
        ]
    );
}
