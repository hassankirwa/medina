//! My Tasks against the database (plan `sales-customers`, phase 4): each role sees what it
//! may decide where it decides it, its own documents marked, and what it decided.

use medina_application::catalogue::search;
use medina_application::context::{Actor, Page};
use medina_application::credit;
use medina_application::identity::Principal;
use medina_application::ports::credit::LimitDecision;
use medina_application::ports::pricing::PriceStore;
use medina_application::ports::store::{IdentityStore, Organization, OrganizationStore};
use medina_application::ports::tasks::{StakePart, TaskDecision, TaskType};
use medina_application::ports::transfers::NewTransferLine;
use medina_application::tasks::{self, Task, TaskFilter, TaskView};
use medina_application::transfers;
use medina_domain::identity::Permission;
use medina_domain::inventory::transfers::TransferStep;
use medina_domain::shared::ids::{BranchId, CreditLimitRequestId};
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;

use crate::prototype::{act_as, location, prefixed_key};

struct World {
    store: PgDirectory,
    pool: PgPool,
    org: Organization,
    finance: Principal,
    director: Principal,
    agent: Principal,
    head_a: Principal,
    head_main: Principal,
    main: BranchId,
    branch_a: BranchId,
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
    let head_a = who("head.a@medina.test").await.expect("head of A");
    let head_main = who("head.main@medina.test").await.expect("head of main");
    let (main, _) = location(&store, &org, "MAIN", "MAIN.WH")
        .await
        .expect("MAIN");
    let (branch_a, _) = location(&store, &org, "BR-A", "BR-A.STORE")
        .await
        .expect("BR-A");
    World {
        store,
        pool,
        org,
        finance,
        director,
        agent,
        head_a,
        head_main,
        main,
        branch_a,
    }
}

impl World {
    async fn waiting(&self, p: &Principal, task_type: Option<TaskType>) -> Vec<Task> {
        tasks::my_tasks(
            &self.store,
            p,
            &TaskFilter {
                task_type,
                limit: Some(200),
                ..TaskFilter::default()
            },
        )
        .await
        .expect("waiting tasks")
        .items
    }

    async fn done(&self, p: &Principal) -> Vec<Task> {
        tasks::my_tasks(
            &self.store,
            p,
            &TaskFilter {
                view: TaskView::Done,
                limit: Some(200),
                ..TaskFilter::default()
            },
        )
        .await
        .expect("done tasks")
        .items
    }
}

fn of(tasks: &[Task], t: TaskType) -> Vec<&Task> {
    tasks.iter().filter(|x| x.row.task_type == t).collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn each_role_sees_what_it_decides(pool: PgPool) {
    let w = world(pool).await;

    // The seed leaves Coast Care's limit request (by finance) and an agreement amendment (by
    // finance) waiting.
    let director = w.waiting(&w.director, None).await;
    let credit = of(&director, TaskType::CreditLimit);
    assert_eq!(
        credit.len(),
        1,
        "the seeded limit request waits for the director"
    );
    assert!(!credit[0].self_created);
    assert!(credit[0].row.title.contains("Coast Care"));
    assert!(matches!(
        credit[0].row.stake[0],
        StakePart::LimitChange { ref to, .. } if to == "130000.00"
    ));
    let agreements = of(&director, TaskType::PriceAgreement);
    assert!(!agreements.is_empty(), "the seeded amendment waits too");
    assert!(agreements.iter().all(|t| t.row.agreement_id.is_some()));
    assert!(agreements.iter().all(|t| !t.self_created));
    // Waiting is oldest first.
    assert!(
        director
            .windows(2)
            .all(|p| p[0].row.requested_at <= p[1].row.requested_at)
    );

    // Finance approves prices but drafted the amendment: listed, marked as theirs. It holds
    // no credit approval.
    let finance = w.waiting(&w.finance, None).await;
    assert!(of(&finance, TaskType::CreditLimit).is_empty());
    let own = of(&finance, TaskType::PriceAgreement);
    assert!(!own.is_empty());
    assert!(own.iter().all(|t| t.self_created));

    // A telesales agent decides nothing.
    assert!(w.waiting(&w.agent, None).await.is_empty());

    // A type filter keeps only that type.
    let only = w.waiting(&w.director, Some(TaskType::CreditLimit)).await;
    assert!(
        only.iter()
            .all(|t| t.row.task_type == TaskType::CreditLimit)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn transfers_wait_at_the_supplying_site(pool: PgPool) {
    let w = world(pool).await;
    let found = search::search_products(&w.store, &w.finance, Some("Synthamox"), None)
        .await
        .expect("search");
    let sku = found.items[0].skus[0].id;
    let units = w.store.sale_units(w.org.id, sku).await.expect("units");
    let unit = units.first().expect("a sale unit").unit_code.clone();
    let meta = w
        .head_a
        .command(None, Some(prefixed_key("tasks-test", "transfer")));
    let t = transfers::create(
        &w.store,
        &w.head_a,
        &meta,
        None,
        w.branch_a,
        Some("for the inbox"),
        vec![NewTransferLine {
            sku,
            unit_code: unit,
            quantity: 2,
        }],
    )
    .await
    .expect("draft");
    transfers::step(
        &w.store,
        &w.head_a,
        &w.head_a.command(None, None),
        t.transfer.id,
        TransferStep::Submit,
        t.transfer.version,
        None,
    )
    .await
    .expect("submit");

    let main = w.waiting(&w.head_main, Some(TaskType::Transfer)).await;
    assert_eq!(main.len(), 1, "the head of main decides it");
    assert_eq!(main[0].row.branch_id, Some(w.main));
    assert!(
        main[0]
            .row
            .stake
            .iter()
            .any(|s| matches!(s, StakePart::Route { .. }))
    );
    // The requesting branch's head cannot approve at main.
    assert!(
        w.waiting(&w.head_a, Some(TaskType::Transfer))
            .await
            .is_empty()
    );
    // A branch filter keeps the supplying site's tasks.
    let filtered = tasks::my_tasks(
        &w.store,
        &w.director,
        &TaskFilter {
            branch: Some(w.branch_a),
            task_type: Some(TaskType::Transfer),
            ..TaskFilter::default()
        },
    )
    .await
    .expect("filtered");
    assert!(filtered.items.is_empty(), "decided at MAIN, not at BR-A");

    // Review 2026-12-08: the read is limited to the caller's sites before its bound, so
    // other sites' transfers never crowd a branch approver's queue out.
    use medina_application::ports::tasks::TaskStore;
    let at_a = w
        .store
        .waiting_tasks(
            w.org.id,
            &[TaskType::Transfer],
            Some(&[w.branch_a]),
            &Default::default(),
            &Default::default(),
        )
        .await
        .expect("BR-A's sites");
    assert!(
        at_a.is_empty(),
        "MAIN-supplied transfers are not read for BR-A"
    );
    let at_main = w
        .store
        .waiting_tasks(
            w.org.id,
            &[TaskType::Transfer],
            Some(&[w.main]),
            &Default::default(),
            &Default::default(),
        )
        .await
        .expect("MAIN's sites");
    assert_eq!(at_main.len(), 1);
    let everywhere = w
        .store
        .waiting_tasks(
            w.org.id,
            &[TaskType::Transfer],
            None,
            &Default::default(),
            &Default::default(),
        )
        .await
        .expect("every site");
    assert_eq!(everywhere.len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn decisions_move_to_done(pool: PgPool) {
    let w = world(pool).await;
    let waiting = w.waiting(&w.director, Some(TaskType::CreditLimit)).await;
    let id = CreditLimitRequestId::from_uuid(waiting[0].row.document_id);
    let version: i32 =
        sqlx::query_scalar("SELECT version FROM credit_limit_requests WHERE id = $1")
            .bind(id.as_uuid())
            .fetch_one(&w.pool)
            .await
            .expect("version");
    credit::decide_limit(
        &w.store,
        &w.director,
        None,
        id,
        version,
        LimitDecision::Approve,
        Some("paid on time"),
    )
    .await
    .expect("approve");

    assert!(
        w.waiting(&w.director, Some(TaskType::CreditLimit))
            .await
            .is_empty()
    );
    let done = w.done(&w.director).await;
    // The seed's opening limits were approved by the director too; this one is newest.
    let decided = of(&done, TaskType::CreditLimit);
    assert!(decided.len() > 1);
    assert_eq!(decided[0].row.document_id, id.as_uuid());
    assert_eq!(decided[0].row.decision, Some(TaskDecision::Approved));
    assert!(decided[0].row.decided_at.is_some());
    assert!(!decided[0].self_created);
    // Nobody else decided it.
    assert!(of(&w.done(&w.finance).await, TaskType::CreditLimit).is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
async fn pages_follow_the_cursor(pool: PgPool) {
    let w = world(pool).await;
    let all = w.waiting(&w.director, None).await;
    assert!(all.len() >= 2, "the seed leaves more than one task");
    let first = tasks::my_tasks(
        &w.store,
        &w.director,
        &TaskFilter {
            limit: Some(1),
            ..TaskFilter::default()
        },
    )
    .await
    .expect("first page");
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.total, all.len());
    let second = tasks::my_tasks(
        &w.store,
        &w.director,
        &TaskFilter {
            limit: Some(1),
            after: first.next_cursor.clone(),
            ..TaskFilter::default()
        },
    )
    .await
    .expect("second page");
    assert_eq!(second.items[0].key(), all[1].key());
}

#[sqlx::test(migrations = "../../migrations")]
async fn quality_decisions_are_one_row_per_line_and_outcome(pool: PgPool) {
    let w = world(pool).await;
    let members = w
        .store
        .list_members(
            w.org.id,
            Page::new(Some(Page::MAX_LIMIT), None).expect("page"),
        )
        .await
        .expect("members")
        .items;
    let verifier = act_as(&w.store, &w.org, &members, "verifier@medina.test")
        .await
        .expect("verifier");

    // The prototype has the verifier release and hold receipt lines at MAIN and BR-A.
    let done = w.done(&verifier).await;
    let quality = of(&done, TaskType::QualityRelease);
    assert!(!quality.is_empty(), "the seed's quality decisions");
    let keys: std::collections::HashSet<String> = quality.iter().map(|t| t.key()).collect();
    assert_eq!(keys.len(), quality.len(), "keys are unique");
    assert!(quality.iter().all(|t| t.row.branch_id.is_some()
        && t.row.line_no.is_some()
        && matches!(
            t.row.decision,
            Some(TaskDecision::Released | TaskDecision::Held)
        )));

    // Whatever still waits in quarantine is listed for the verifier where they release.
    let waiting = w.waiting(&verifier, Some(TaskType::QualityRelease)).await;
    assert!(waiting.iter().all(|t| {
        t.row.branch_id.is_some_and(|b| {
            verifier
                .access
                .require_at(Permission::QualityRelease, b)
                .is_ok()
        }) && t
            .row
            .stake
            .iter()
            .any(|s| matches!(s, StakePart::Quantity { quantity, .. } if *quantity > 0))
    }));
    // Nobody without the release decides it.
    assert!(of(&w.waiting(&w.finance, None).await, TaskType::QualityRelease).is_empty());
}
