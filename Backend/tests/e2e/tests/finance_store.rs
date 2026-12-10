//! Postgres finance store (plan `finance`, phase 1): posting, reversing and matching through
//! the application's port, with the database's refusals mapped to business errors.

use medina_application::AppError;
use medina_application::context::Page;
use medina_application::context::{Actor, CommandMeta, IdempotencyKey};
use medina_application::ports::finance::{
    EntryFilter, EntryStatus, FinanceStore, NewMatch, PostedEntry,
};
use medina_domain::finance::entry::{EntryDraft, LineDraft, Partner, Side, Source};
use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceAccountId, FinanceEntryId, FinanceJournalId, OrganizationId,
    UserId,
};
use medina_e2e::World;
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;
use time::{Date, Month};
use uuid::Uuid;

struct Books {
    pool: PgPool,
    store: PgDirectory,
    org: OrganizationId,
    other_org: OrganizationId,
    main: BranchId,
    clerk: UserId,
    customer: CustomerId,
}

fn m(text: &str) -> Money {
    Money::parse("amount", text).expect(text)
}

fn day(d: u8) -> Date {
    Date::from_calendar_date(2026, Month::December, d).expect("date")
}

fn precondition(result: Result<impl std::fmt::Debug, AppError>) -> &'static str {
    match result.expect_err("refused") {
        AppError::Precondition { code, .. } | AppError::Duplicate { code, .. } => code,
        other => panic!("expected a coded refusal, got {other:?}"),
    }
}

impl Books {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let clerk = Uuid::now_v7();
        sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $2)")
            .bind(clerk)
            .bind("grace@example.test")
            .execute(&pool)
            .await
            .expect("user");
        let customer = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO customers (id, organization_id, number, name, name_key, customer_type,
                                    price_level, payment_terms, home_branch_id, synthetic, created_by, updated_by)
             VALUES ($1, $2, 1, 'Coast Care Pharmacy', 'coast care pharmacy', 'pharmacy', 'wholesale',
                     'days30', $3, true, $4, $4)",
        )
        .bind(customer)
        .bind(w.org.id.as_uuid())
        .bind(w.main.id.as_uuid())
        .bind(clerk)
        .execute(&pool)
        .await
        .expect("customer");
        Self {
            pool,
            store: w.directory.clone(),
            org: w.org.id,
            other_org: w.other_org.id,
            main: w.main.id,
            clerk: UserId::from_uuid(clerk),
            customer: CustomerId::from_uuid(customer),
        }
    }

    fn meta(&self, key: &str) -> CommandMeta {
        CommandMeta {
            organization_id: self.org,
            actor: Actor::User {
                user_id: self.clerk,
                session_id: None,
            },
            request_id: None,
            idempotency: Some(IdempotencyKey {
                key: key.to_owned(),
                request_hash: "a".repeat(64),
            }),
        }
    }

    fn fresh(&self) -> CommandMeta {
        self.meta(&Uuid::now_v7().to_string())
    }

    async fn account(&self, code: &str) -> FinanceAccountId {
        let id: Uuid = sqlx::query_scalar(
            "SELECT id FROM finance_accounts WHERE organization_id = $1 AND code = $2",
        )
        .bind(self.org.as_uuid())
        .bind(code)
        .fetch_one(&self.pool)
        .await
        .expect("account");
        FinanceAccountId::from_uuid(id)
    }

    async fn journal(&self, code: &str) -> FinanceJournalId {
        let id: Uuid = sqlx::query_scalar(
            "SELECT id FROM finance_journals WHERE organization_id = $1 AND code = $2",
        )
        .bind(self.org.as_uuid())
        .bind(code)
        .fetch_one(&self.pool)
        .await
        .expect("journal");
        FinanceJournalId::from_uuid(id)
    }

    fn line(
        &self,
        account: FinanceAccountId,
        partner: Partner,
        side: Side,
        amount: &str,
    ) -> LineDraft {
        LineDraft {
            account,
            partner,
            description: None,
            tax_code: None,
            due_date: None,
            side,
            amount: m(amount),
        }
    }

    /// Dr receivables (the customer) / Cr sales.
    async fn invoice(&self, amount: &str, date: Date) -> EntryDraft {
        let receivable = self.account("1100").await;
        let sales = self.account("4000").await;
        EntryDraft {
            branch: self.main,
            journal: self.journal("SAL").await,
            date,
            source: Source {
                kind: "opening_invoice".into(),
                id: Uuid::now_v7(),
            },
            description: Some("Opening invoice".into()),
            approved_by: None,
            lines: vec![
                LineDraft {
                    due_date: Some(day(31)),
                    ..self.line(
                        receivable,
                        Partner::Customer(self.customer),
                        Side::Debit,
                        amount,
                    )
                },
                self.line(sales, Partner::None, Side::Credit, amount),
            ],
        }
    }

    /// Dr M-Pesa / Cr receivables (the customer).
    async fn payment(&self, amount: &str) -> EntryDraft {
        let receivable = self.account("1100").await;
        let mpesa = self.account("1010").await;
        EntryDraft {
            branch: self.main,
            journal: self.journal("MPESA").await,
            date: day(8),
            source: Source {
                kind: "customer_payment".into(),
                id: Uuid::now_v7(),
            },
            description: None,
            approved_by: None,
            lines: vec![
                self.line(mpesa, Partner::None, Side::Debit, amount),
                self.line(
                    receivable,
                    Partner::Customer(self.customer),
                    Side::Credit,
                    amount,
                ),
            ],
        }
    }

    async fn post(&self, entry: &EntryDraft) -> PostedEntry {
        self.store
            .post_entry(&self.fresh(), entry)
            .await
            .expect("posted")
    }

    async fn reload(&self, entry: &PostedEntry) -> PostedEntry {
        self.store
            .get_entry(self.org, entry.id)
            .await
            .expect("read")
            .expect("found")
    }

    async fn entries(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM finance_entries WHERE organization_id = $1")
            .bind(self.org.as_uuid())
            .fetch_one(&self.pool)
            .await
            .expect("count")
    }

    async fn audits(&self, action: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM audit_events WHERE organization_id = $1 AND action = $2",
        )
        .bind(self.org.as_uuid())
        .bind(action)
        .fetch_one(&self.pool)
        .await
        .expect("audit count")
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_posted_entry_is_numbered_audited_and_replayed_once(pool: PgPool) {
    let b = Books::new(pool).await;
    let draft = b.invoice("11600.50", day(8)).await;
    let meta = b.meta("post-once");
    let first = b.store.post_entry(&meta, &draft).await.expect("posted");
    assert_eq!(first.code, "JE-2026-00001");
    assert_eq!(first.journal_code, "SAL");
    assert_eq!(first.lines.len(), 2);
    assert_eq!(first.lines[0].side, Side::Debit);
    assert_eq!(first.lines[0].amount, m("11600.50"));
    assert_eq!(first.lines[0].balance_due, Some(m("11600.50")));
    assert_eq!(first.lines[0].partner, Partner::Customer(b.customer));
    assert_eq!(first.lines[0].due_date, Some(day(31)));
    assert_eq!(
        first.lines[1].balance_due, None,
        "sales lines have nothing due"
    );
    assert_eq!(first.posted_by, b.clerk);

    let again = b.store.post_entry(&meta, &draft).await.expect("replayed");
    assert_eq!(again.id, first.id, "the same key gives back the same entry");
    assert_eq!(b.entries().await, 1);
    assert_eq!(b.audits("finance.entry_posted").await, 1);

    let next = b.post(&b.invoice("10", day(9)).await).await;
    assert_eq!(next.code, "JE-2026-00002");
    assert_eq!(
        precondition(b.store.post_entry(&b.fresh(), &draft).await),
        "ALREADY_POSTED",
        "a document posts once"
    );
    assert!(
        b.store
            .get_entry(b.other_org, first.id)
            .await
            .expect("read")
            .is_none()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn database_rules_and_closed_months_refuse_with_a_code(pool: PgPool) {
    let b = Books::new(pool).await;
    let mut orphan = b.invoice("100", day(8)).await;
    orphan.lines[0].partner = Partner::None;
    assert_eq!(
        precondition(b.store.post_entry(&b.fresh(), &orphan).await),
        "ENTRY_RULES",
        "a receivable line names its customer"
    );

    sqlx::query(
        "INSERT INTO finance_periods (organization_id, month, status, changed_by)
         VALUES ($1, '2026-11-01', 'closed', $2)",
    )
    .bind(b.org.as_uuid())
    .bind(b.clerk.as_uuid())
    .execute(&b.pool)
    .await
    .expect("close November");
    assert_eq!(
        precondition(
            b.store
                .post_entry(
                    &b.fresh(),
                    &b.invoice("100", day(8).replace_month(Month::November).expect("date"))
                        .await
                )
                .await
        ),
        "PERIOD_CLOSED"
    );
    assert_eq!(b.entries().await, 0, "nothing was kept from either refusal");
    assert_eq!(b.audits("finance.entry_posted").await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn matching_settles_lines_and_unmatching_restores_them(pool: PgPool) {
    let b = Books::new(pool).await;
    let invoice = b.post(&b.invoice("1000", day(1)).await).await;
    let payment = b.post(&b.payment("600").await).await;
    let (debit, credit) = (invoice.lines[0].id, payment.lines[1].id);

    assert_eq!(
        precondition(
            b.store
                .match_lines(
                    &b.fresh(),
                    &NewMatch {
                        debit_line: debit,
                        credit_line: credit,
                        amount: m("600.01")
                    }
                )
                .await
        ),
        "MATCH_TOO_LARGE"
    );
    assert!(
        matches!(
            b.store
                .match_lines(
                    &b.fresh(),
                    &NewMatch {
                        debit_line: payment.lines[0].id,
                        credit_line: credit,
                        amount: m("1"),
                    },
                )
                .await,
            Err(AppError::NotFound("open line"))
        ),
        "the bank line is not an open item"
    );
    assert_eq!(
        precondition(
            b.store
                .match_lines(
                    &b.fresh(),
                    &NewMatch {
                        debit_line: credit,
                        credit_line: debit,
                        amount: m("1"),
                    },
                )
                .await
        ),
        "MATCH_MISMATCH",
        "the sides are swapped"
    );

    let matched = b
        .store
        .match_lines(
            &b.fresh(),
            &NewMatch {
                debit_line: debit,
                credit_line: credit,
                amount: m("600"),
            },
        )
        .await
        .expect("matched");
    assert_eq!(
        b.reload(&invoice).await.lines[0].balance_due,
        Some(m("400"))
    );
    assert_eq!(b.reload(&payment).await.lines[1].balance_due, Some(m("0")));

    let undone = b
        .store
        .unmatch(&b.fresh(), matched.id, "Paid the wrong invoice")
        .await
        .expect("unmatched");
    assert_eq!(undone.undone_by, Some(b.clerk));
    assert_eq!(
        undone.undo_reason.as_deref(),
        Some("Paid the wrong invoice")
    );
    assert_eq!(
        b.reload(&invoice).await.lines[0].balance_due,
        Some(m("1000"))
    );
    assert!(matches!(
        b.store.unmatch(&b.fresh(), matched.id, "again").await,
        Err(AppError::InvalidState(_))
    ));
    assert_eq!(b.audits("finance.lines_matched").await, 1);
    assert_eq!(b.audits("finance.lines_unmatched").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_reversal_mirrors_once_and_settles_both_entries(pool: PgPool) {
    let b = Books::new(pool).await;
    let invoice = b.post(&b.invoice("1000", day(1)).await).await;
    let payment = b.post(&b.payment("250").await).await;
    let matched = b
        .store
        .match_lines(
            &b.fresh(),
            &NewMatch {
                debit_line: invoice.lines[0].id,
                credit_line: payment.lines[1].id,
                amount: m("250"),
            },
        )
        .await
        .expect("matched");
    assert_eq!(
        precondition(
            b.store
                .reverse_entry(&b.fresh(), invoice.id, day(8), "Wrong customer")
                .await
        ),
        "MATCHED_PAYMENTS"
    );
    assert_eq!(b.entries().await, 2, "the refused reversal left nothing");

    b.store
        .unmatch(&b.fresh(), matched.id, "Moving the payment")
        .await
        .expect("unmatched");
    let reversal = b
        .store
        .reverse_entry(&b.fresh(), invoice.id, day(8), "Wrong customer")
        .await
        .expect("reversed");
    assert_eq!(reversal.code, "JE-2026-00003");
    let back = reversal.reverses.clone().expect("links to the original");
    assert_eq!((back.id, back.code.as_str()), (invoice.id, "JE-2026-00001"));
    assert_eq!(reversal.reason.as_deref(), Some("Wrong customer"));
    assert_eq!(reversal.source.kind, "entry_reversal");
    assert_eq!(reversal.lines[0].side, Side::Credit);
    assert_eq!(reversal.lines[0].balance_due, Some(m("0")));
    let original = b.reload(&invoice).await;
    let by = original.reversed_by.clone().expect("links to the reversal");
    assert_eq!((by.id, by.entry_date), (reversal.id, day(8)));
    assert_eq!(by.reason.as_deref(), Some("Wrong customer"));
    let history = &original.lines[0].matches;
    assert_eq!(
        history.len(),
        2,
        "the undone payment match and the reversal's"
    );
    assert!(history[0].undone_at.is_some());
    assert_eq!(history[0].other_entry, payment.id);
    assert_eq!(history[1].other_entry_code, reversal.code);
    assert_eq!(
        original.lines[0].partner_name.as_deref(),
        Some("Coast Care Pharmacy")
    );
    assert_eq!(original.posted_by_name, "grace@example.test");
    assert_eq!(
        original.lines[0].balance_due,
        Some(m("0")),
        "settled by its reversal"
    );
    assert_eq!(
        b.reload(&payment).await.lines[1].balance_due,
        Some(m("250")),
        "the payment is free again"
    );

    assert_eq!(
        precondition(
            b.store
                .reverse_entry(&b.fresh(), invoice.id, day(8), "Again")
                .await
        ),
        "ALREADY_REVERSED"
    );
    assert_eq!(
        precondition(
            b.store
                .reverse_entry(&b.fresh(), reversal.id, day(8), "Undo")
                .await
        ),
        "ENTRY_RULES"
    );
    assert!(matches!(
        b.store
            .reverse_entry(&b.fresh(), payment.id, day(8), "x")
            .await
            .map(|_| ()),
        Ok(())
    ));
    assert!(matches!(
        b.store
            .reverse_entry(
                &b.fresh(),
                FinanceEntryId::from_uuid(Uuid::now_v7()),
                day(8),
                "x"
            )
            .await,
        Err(AppError::NotFound(_))
    ));
    assert_eq!(b.audits("finance.entry_reversed").await, 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn entries_list_newest_first_with_filters_and_pages(pool: PgPool) {
    let b = Books::new(pool).await;
    let first = b.post(&b.invoice("100", day(1)).await).await;
    let second = b.post(&b.payment("40").await).await;
    let third = b.post(&b.invoice("7900.60", day(9)).await).await;
    b.store
        .reverse_entry(&b.fresh(), first.id, day(10), "Duplicate")
        .await
        .expect("reversed");
    let list = |filter: EntryFilter, limit: u32, after: Option<Uuid>| {
        let store = b.store.clone();
        let org = b.org;
        async move {
            store
                .list_entries(org, &filter, Page::new(Some(limit), after).expect("page"))
                .await
                .expect("listed")
        }
    };

    let all = list(EntryFilter::default(), 50, None).await;
    let codes: Vec<&str> = all.items.iter().map(|e| e.code.as_str()).collect();
    assert_eq!(
        codes,
        [
            "JE-2026-00004",
            "JE-2026-00003",
            "JE-2026-00002",
            "JE-2026-00001"
        ],
        "newest date first"
    );
    let reversal = &all.items[0];
    assert_eq!(reversal.reverses.as_ref().map(|l| l.id), Some(first.id));
    assert_eq!(reversal.status, EntryStatus::Posted);
    assert_eq!(all.items[3].status, EntryStatus::Reversed);
    assert_eq!(all.items[1].total, m("7900.60"));
    assert_eq!(
        all.items[1].partner_name.as_deref(),
        Some("Coast Care Pharmacy")
    );
    assert_eq!(all.items[1].partner_count, 1);
    assert_eq!(all.items[1].journal_code, "SAL");
    assert!(all.next_cursor.is_none());

    let page_one = list(EntryFilter::default(), 3, None).await;
    assert_eq!(page_one.items.len(), 3);
    let page_two = list(EntryFilter::default(), 3, page_one.next_cursor).await;
    assert_eq!(
        page_two.items.iter().map(|e| e.id).collect::<Vec<_>>(),
        [first.id]
    );

    let mpesa = b.journal("MPESA").await;
    let only = |f: EntryFilter| async {
        list(f, 50, None)
            .await
            .items
            .into_iter()
            .map(|e| e.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        only(EntryFilter {
            journal: Some(mpesa),
            ..Default::default()
        })
        .await,
        [second.id]
    );
    assert_eq!(
        only(EntryFilter {
            status: Some(EntryStatus::Reversed),
            ..Default::default()
        })
        .await,
        [first.id]
    );
    assert_eq!(
        only(EntryFilter {
            account: Some(b.account("1010").await),
            ..Default::default()
        })
        .await,
        [second.id]
    );
    assert_eq!(
        only(EntryFilter {
            search: Some("je-2026-00003".into()),
            ..Default::default()
        })
        .await,
        [third.id]
    );
    assert_eq!(
        only(EntryFilter {
            search: Some("coast".into()),
            ..Default::default()
        })
        .await
        .len(),
        4
    );
    assert!(
        only(EntryFilter {
            search: Some("%".into()),
            ..Default::default()
        })
        .await
        .is_empty()
    );
    assert!(
        only(EntryFilter {
            month: Some(Date::from_calendar_date(2026, Month::November, 15).expect("date")),
            ..Default::default()
        })
        .await
        .is_empty()
    );
    assert_eq!(
        only(EntryFilter {
            month: Some(day(20)),
            branch: Some(b.main),
            ..Default::default()
        })
        .await
        .len(),
        4
    );
    let other = b
        .store
        .list_entries(
            b.other_org,
            &EntryFilter::default(),
            Page::new(None, None).expect("page"),
        )
        .await
        .expect("listed");
    assert!(
        other.items.is_empty(),
        "another organization sees none of them"
    );
}
