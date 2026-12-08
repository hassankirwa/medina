//! Database guards of the finance sub-ledger (migration `finance_ledger`, plan `finance` phase 1).
//!
//! These write SQL directly, bypassing the application, to prove the rules hold for any writer:
//! entries balance in whole cents, numbers have no gaps, posted history is fixed, closed months
//! refuse postings, reversals mirror once, and receivable and payable lines keep a balance due.

use std::sync::Arc;

use medina_e2e::World;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

struct Books {
    pool: PgPool,
    org: Uuid,
    other_org: Uuid,
    user: Uuid,
    checker: Uuid,
    main: Uuid,
    br_a: Uuid,
    customer: Uuid,
    supplier: Uuid,
    other_customer: Uuid,
}

/// One line: account code, partner, debit, credit (as text, so cents are exact).
#[derive(Clone, Copy)]
enum Partner {
    None,
    Customer(Uuid),
    Supplier(Uuid),
}

type Line<'a> = (&'a str, Partner, &'a str, &'a str);

fn constraint(result: Result<impl std::fmt::Debug, sqlx::Error>) -> String {
    let error = result.expect_err("refused");
    error
        .as_database_error()
        .and_then(|e| e.constraint())
        .unwrap_or_else(|| panic!("no constraint: {error}"))
        .to_owned()
}

async fn user(pool: &PgPool, email: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $2)")
        .bind(id)
        .bind(email)
        .execute(pool)
        .await
        .expect("user");
    id
}

impl Books {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let user = user(&pool, "joseph@example.test").await;
        let checker = user_checker(&pool).await;
        let org = w.org.id.as_uuid();
        let other_org = w.other_org.id.as_uuid();
        let main = w.main.id.as_uuid();
        let customer = customer(&pool, org, main, user, 1, "Coast Care Pharmacy").await;
        let other_customer = customer_in(&pool, other_org, w.other_branch.id.as_uuid(), user).await;
        let supplier = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO suppliers (id, organization_id, code, name, synthetic, created_by, updated_by)
             VALUES ($1, $2, 'GSK', 'GSK Kenya (synthetic)', true, $3, $3)",
        )
        .bind(supplier)
        .bind(org)
        .bind(user)
        .execute(&pool)
        .await
        .expect("supplier");
        Self {
            pool,
            org,
            other_org,
            user,
            checker,
            main,
            br_a: w.br_a.id.as_uuid(),
            customer,
            supplier,
            other_customer,
        }
    }

    async fn account(&self, code: &str) -> Uuid {
        sqlx::query_scalar(
            "SELECT id FROM finance_accounts WHERE organization_id = $1 AND code = $2",
        )
        .bind(self.org)
        .bind(code)
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|_| panic!("account {code}"))
    }

    async fn journal(&self, code: &str) -> Uuid {
        sqlx::query_scalar(
            "SELECT id FROM finance_journals WHERE organization_id = $1 AND code = $2",
        )
        .bind(self.org)
        .bind(code)
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|_| panic!("journal {code}"))
    }

    /// Inserts the entry and its lines on `conn`, without committing.
    async fn write(
        &self,
        conn: &mut PgConnection,
        date: &str,
        lines: &[Line<'_>],
        reverses: Option<Uuid>,
    ) -> Result<Uuid, sqlx::Error> {
        let id = Uuid::now_v7();
        let journal: Uuid = sqlx::query_scalar(
            "SELECT id FROM finance_journals WHERE organization_id = $1 AND code = $2",
        )
        .bind(self.org)
        .bind(if reverses.is_some() { "ADJ" } else { "SAL" })
        .fetch_one(&mut *conn)
        .await?;
        let (source_type, source_id, reason) = match reverses {
            Some(r) => ("entry_reversal", r, Some("wrong customer")),
            None => ("test_document", Uuid::now_v7(), None),
        };
        sqlx::query(
            "INSERT INTO finance_entries (id, organization_id, branch_id, journal_id, year, number,
                                          entry_date, source_type, source_id, reverses_entry_id,
                                          reason, posted_by)
             VALUES ($1, $2, $3, $4, 0, 1, $5::date, $6, $7, $8, $9, $10)",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.main)
        .bind(journal)
        .bind(date)
        .bind(source_type)
        .bind(source_id)
        .bind(reverses)
        .bind(reason)
        .bind(self.user)
        .execute(&mut *conn)
        .await?;
        for (no, (code, partner, debit, credit)) in lines.iter().enumerate() {
            let account: Uuid = sqlx::query_scalar(
                "SELECT id FROM finance_accounts WHERE organization_id = $1 AND code = $2",
            )
            .bind(self.org)
            .bind(*code)
            .fetch_one(&mut *conn)
            .await?;
            let (customer, supplier) = match partner {
                Partner::None => (None, None),
                Partner::Customer(c) => (Some(*c), None),
                Partner::Supplier(s) => (None, Some(*s)),
            };
            sqlx::query(
                "INSERT INTO finance_lines (id, entry_id, line_no, organization_id, account_id,
                                            customer_id, supplier_id, debit, credit)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8::numeric, $9::numeric)",
            )
            .bind(Uuid::now_v7())
            .bind(id)
            .bind(i16::try_from(no + 1).expect("line no"))
            .bind(self.org)
            .bind(account)
            .bind(customer)
            .bind(supplier)
            .bind(*debit)
            .bind(*credit)
            .execute(&mut *conn)
            .await?;
        }
        Ok(id)
    }

    /// Posts in its own transaction; the commit runs the rules.
    async fn post(&self, date: &str, lines: &[Line<'_>]) -> Result<Uuid, sqlx::Error> {
        let mut tx = self.pool.begin().await.expect("begin");
        let id = self.write(&mut tx, date, lines, None).await?;
        tx.commit().await?;
        Ok(id)
    }

    async fn reverse(&self, date: &str, of: Uuid, lines: &[Line<'_>]) -> Result<Uuid, sqlx::Error> {
        let mut tx = self.pool.begin().await.expect("begin");
        let id = self.write(&mut tx, date, lines, Some(of)).await?;
        tx.commit().await?;
        Ok(id)
    }

    async fn number(&self, entry: Uuid) -> (i16, i64) {
        sqlx::query_as("SELECT year, number FROM finance_entries WHERE id = $1")
            .bind(entry)
            .fetch_one(&self.pool)
            .await
            .expect("entry")
    }

    async fn count(&self, table: &str) -> i64 {
        let sql = match table {
            "finance_entries" => "SELECT count(*) FROM finance_entries WHERE organization_id = $1",
            "finance_open_items" => {
                "SELECT count(*) FROM finance_open_items WHERE organization_id = $1"
            }
            other => panic!("no count for {other}"),
        };
        sqlx::query_scalar(sql)
            .bind(self.org)
            .fetch_one(&self.pool)
            .await
            .expect("count")
    }

    fn invoice(&self) -> Vec<Line<'static>> {
        vec![
            ("1100", Partner::Customer(self.customer), "11600.00", "0"),
            ("4000", Partner::None, "0", "10000.00"),
            ("2200", Partner::None, "0", "1600.00"),
        ]
    }
}

async fn user_checker(pool: &PgPool) -> Uuid {
    user(pool, "grace@example.test").await
}

async fn customer(
    pool: &PgPool,
    org: Uuid,
    branch: Uuid,
    by: Uuid,
    number: i32,
    name: &str,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO customers (id, organization_id, number, name, name_key, customer_type,
                                price_level, payment_terms, home_branch_id, synthetic, created_by, updated_by)
         VALUES ($1, $2, $3, $4, lower($4), 'pharmacy', 'wholesale', 'days30', $5, true, $6, $6)",
    )
    .bind(id)
    .bind(org)
    .bind(number)
    .bind(name)
    .bind(branch)
    .bind(by)
    .execute(pool)
    .await
    .expect("customer");
    id
}

async fn customer_in(pool: &PgPool, org: Uuid, branch: Uuid, by: Uuid) -> Uuid {
    customer(pool, org, branch, by, 1, "Other Org Chemist").await
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_organization_and_branch_gets_default_accounts_and_journals(pool: PgPool) {
    let b = Books::new(pool).await;
    for code in [
        "1100", "2100", "2200", "1300", "1150", "1010", "1020", "3900", "5100", "6100",
    ] {
        b.account(code).await;
    }
    for code in ["SAL", "PUR", "MPESA", "BANK", "ADJ"] {
        b.journal(code).await;
    }
    let tills: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM finance_journals j JOIN finance_accounts a ON a.id = j.default_account_id
         WHERE j.organization_id = $1 AND j.kind = 'cash' AND a.kind = 'cash' AND a.branch_id = j.branch_id",
    )
    .bind(b.org)
    .fetch_one(&b.pool)
    .await
    .expect("tills");
    let branches: i64 =
        sqlx::query_scalar("SELECT count(*) FROM branches WHERE organization_id = $1")
            .bind(b.org)
            .fetch_one(&b.pool)
            .await
            .expect("branches");
    assert_eq!(tills, branches, "one till per branch");
    let other: i64 =
        sqlx::query_scalar("SELECT count(*) FROM finance_accounts WHERE organization_id = $1")
            .bind(b.other_org)
            .fetch_one(&b.pool)
            .await
            .expect("other org");
    assert!(other >= 16, "the other organization has its own accounts");

    // An account's code and kind never change; its name may.
    let receivables = b.account("1100").await;
    sqlx::query("UPDATE finance_accounts SET name = 'Trade debtors' WHERE id = $1")
        .bind(receivables)
        .execute(&b.pool)
        .await
        .expect("rename");
    assert_eq!(
        constraint(
            sqlx::query("UPDATE finance_accounts SET kind = 'expense' WHERE id = $1")
                .bind(receivables)
                .execute(&b.pool)
                .await
        ),
        "finance_accounts_fixed"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_balanced_entry_posts_numbered_by_its_year_and_opens_a_balance_due(pool: PgPool) {
    let b = Books::new(pool).await;
    let first = b.post("2026-12-09", &b.invoice()).await.expect("posts");
    let second = b.post("2026-12-10", &b.invoice()).await.expect("posts");
    let next_year = b.post("2027-01-02", &b.invoice()).await.expect("posts");
    assert_eq!(b.number(first).await, (2026, 1));
    assert_eq!(b.number(second).await, (2026, 2));
    assert_eq!(
        b.number(next_year).await,
        (2027, 1),
        "the count restarts each year"
    );

    let (side, amount, due): (String, String, String) = sqlx::query_as(
        "SELECT o.side, o.amount::text, o.balance_due::text FROM finance_open_items o
         JOIN finance_lines l ON l.id = o.line_id WHERE l.entry_id = $1",
    )
    .bind(first)
    .fetch_one(&b.pool)
    .await
    .expect("one open item: the receivable line only");
    assert_eq!(
        (side.as_str(), amount.as_str(), due.as_str()),
        ("debit", "11600.00", "11600.00")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_entry_that_breaks_a_rule_leaves_nothing_and_gives_its_number_back(pool: PgPool) {
    let b = Books::new(pool).await;
    let c = Partner::Customer(b.customer);
    let s = Partner::Supplier(b.supplier);
    let cases: [(&str, Vec<Line<'_>>); 5] = [
        (
            "not balanced",
            vec![
                ("1100", c, "100.00", "0"),
                ("4000", Partner::None, "0", "99.99"),
            ],
        ),
        ("one line", vec![("6900", Partner::None, "0.01", "0")]),
        (
            "receivable without customer",
            vec![
                ("1100", Partner::None, "5.00", "0"),
                ("4000", Partner::None, "0", "5.00"),
            ],
        ),
        (
            "receivable with supplier",
            vec![
                ("1100", s, "5.00", "0"),
                ("4000", Partner::None, "0", "5.00"),
            ],
        ),
        (
            "payable without supplier",
            vec![
                ("5000", Partner::None, "5.00", "0"),
                ("2100", c, "0", "5.00"),
            ],
        ),
    ];
    for (what, lines) in cases {
        assert_eq!(
            constraint(b.post("2026-12-09", &lines).await),
            "finance_entries_rules",
            "{what}"
        );
    }
    assert_eq!(b.count("finance_entries").await, 0);
    assert_eq!(b.count("finance_open_items").await, 0);
    let entry = b.post("2026-12-09", &b.invoice()).await.expect("posts");
    assert_eq!(
        b.number(entry).await,
        (2026, 1),
        "refused entries gave their numbers back"
    );

    // Whole cents, one side per line.
    let half_cent = vec![
        ("6900", Partner::None, "0.005", "0"),
        ("1020", Partner::None, "0", "0.005"),
    ];
    assert_eq!(
        constraint(b.post("2026-12-09", &half_cent).await),
        "finance_lines_cents"
    );
    let both = vec![
        ("6900", Partner::None, "1.00", "1.00"),
        ("1020", Partner::None, "0", "0"),
    ];
    assert_eq!(
        constraint(b.post("2026-12-09", &both).await),
        "finance_lines_one_side"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn posted_history_is_fixed_and_balances_change_only_through_the_ledger(pool: PgPool) {
    let b = Books::new(pool).await;
    let entry = b.post("2026-12-09", &b.invoice()).await.expect("posts");
    for sql in [
        "UPDATE finance_entries SET description = 'edited' WHERE id = $1",
        "DELETE FROM finance_entries WHERE id = $1",
        "UPDATE finance_lines SET debit = debit + 1 WHERE entry_id = $1",
        "DELETE FROM finance_lines WHERE entry_id = $1",
    ] {
        assert_eq!(
            constraint(sqlx::query(sql).bind(entry).execute(&b.pool).await),
            "finance_ledger_fixed",
            "{sql}"
        );
    }
    assert_eq!(
        constraint(
            sqlx::query(
                "UPDATE finance_open_items SET balance_due = 0
                 WHERE line_id IN (SELECT id FROM finance_lines WHERE entry_id = $1)"
            )
            .bind(entry)
            .execute(&b.pool)
            .await
        ),
        "finance_open_items_projection"
    );
    assert_eq!(
        constraint(
            sqlx::query(
                "UPDATE finance_document_numbers SET last_number = 1 WHERE organization_id = $1"
            )
            .bind(b.org)
            .execute(&b.pool)
            .await
        ),
        "finance_document_numbers_fixed"
    );

    // A line cannot be added to an entry posted earlier.
    let late = sqlx::query(
        "INSERT INTO finance_lines (id, entry_id, line_no, organization_id, account_id, debit, credit)
         VALUES ($1, $2, 9, $3, $4, 1, 0)",
    )
    .bind(Uuid::now_v7())
    .bind(entry)
    .bind(b.org)
    .bind(b.account("6900").await)
    .execute(&b.pool)
    .await;
    assert_eq!(constraint(late), "finance_lines_with_entry");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_closed_month_refuses_postings_dated_in_it(pool: PgPool) {
    let b = Books::new(pool).await;
    sqlx::query(
        "INSERT INTO finance_periods (organization_id, month, status, changed_by)
         VALUES ($1, '2026-11-01', 'closed', $2)",
    )
    .bind(b.org)
    .bind(b.checker)
    .execute(&b.pool)
    .await
    .expect("close November");
    assert_eq!(
        constraint(b.post("2026-11-30", &b.invoice()).await),
        "finance_period_closed"
    );
    b.post("2026-12-01", &b.invoice())
        .await
        .expect("December is open");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_reversal_mirrors_one_entry_once(pool: PgPool) {
    let b = Books::new(pool).await;
    let c = Partner::Customer(b.customer);
    let entry = b.post("2026-12-09", &b.invoice()).await.expect("posts");
    let mirror: Vec<Line<'_>> = vec![
        ("1100", c, "0", "11600.00"),
        ("4000", Partner::None, "10000.00", "0"),
        ("2200", Partner::None, "1600.00", "0"),
    ];
    let wrong: Vec<Line<'_>> = vec![
        ("1100", c, "0", "11600.00"),
        ("4000", Partner::None, "11600.00", "0"),
    ];
    assert_eq!(
        constraint(b.reverse("2026-12-10", entry, &wrong).await),
        "finance_entries_rules"
    );
    let reversal = b
        .reverse("2026-12-10", entry, &mirror)
        .await
        .expect("reverses");
    // The reversal's source is the entry it reverses, so a second one is refused as a repeat.
    assert_eq!(
        constraint(b.reverse("2026-12-11", entry, &mirror).await),
        "finance_entries_source_once"
    );
    let back: Vec<Line<'_>> = b.invoice();
    assert_eq!(
        constraint(b.reverse("2026-12-11", reversal, &back).await),
        "finance_entries_rules"
    );

    // A reversal names its reason.
    let mut tx = b.pool.begin().await.expect("begin");
    let no_reason = sqlx::query(
        "INSERT INTO finance_entries (id, organization_id, branch_id, journal_id, year, number, entry_date,
                                      source_type, source_id, reverses_entry_id, posted_by)
         VALUES ($1, $2, $3, $4, 0, 1, '2026-12-11', 'entry_reversal', $5, $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(b.org)
    .bind(b.main)
    .bind(b.journal("ADJ").await)
    .bind(entry)
    .bind(b.user)
    .execute(&mut *tx)
    .await;
    assert_eq!(constraint(no_reason), "finance_entries_reversal_source");
}

#[sqlx::test(migrations = "../../migrations")]
async fn entries_stay_inside_their_organization_and_need_a_second_person_to_approve(pool: PgPool) {
    let b = Books::new(pool).await;
    let foreign = vec![
        ("1100", Partner::Customer(b.other_customer), "5.00", "0"),
        ("4000", Partner::None, "0", "5.00"),
    ];
    let refused = b
        .post("2026-12-09", &foreign)
        .await
        .expect_err("other organization's customer");
    assert!(
        refused
            .as_database_error()
            .is_some_and(|e| e.is_foreign_key_violation())
    );

    let same_person = sqlx::query(
        "INSERT INTO finance_entries (id, organization_id, branch_id, journal_id, year, number, entry_date,
                                      source_type, source_id, posted_by, approved_by)
         VALUES ($1, $2, $3, $4, 0, 1, '2026-12-09', 'test_document', $5, $6, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(b.org)
    .bind(b.br_a)
    .bind(b.journal("ADJ").await)
    .bind(Uuid::now_v7())
    .bind(b.user)
    .execute(&b.pool)
    .await;
    assert_eq!(constraint(same_person), "finance_entries_second_person");
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_postings_take_consecutive_numbers(pool: PgPool) {
    let b = Arc::new(Books::new(pool).await);
    let tasks: Vec<_> = (0..8)
        .map(|_| {
            let b = Arc::clone(&b);
            tokio::spawn(async move { b.post("2026-12-09", &b.invoice()).await.expect("posts") })
        })
        .collect();
    let mut numbers = Vec::new();
    for task in tasks {
        let entry = task.await.expect("task");
        numbers.push(b.number(entry).await.1);
    }
    numbers.sort_unstable();
    assert_eq!(numbers, (1..=8).collect::<Vec<i64>>());
}

impl Books {
    /// The open line of `entry` on account `code`.
    async fn line(&self, entry: Uuid, code: &str) -> Uuid {
        sqlx::query_scalar(
            "SELECT l.id FROM finance_lines l JOIN finance_accounts a ON a.id = l.account_id
             WHERE l.entry_id = $1 AND a.code = $2",
        )
        .bind(entry)
        .bind(code)
        .fetch_one(&self.pool)
        .await
        .expect("line")
    }

    async fn matched(&self, debit: Uuid, credit: Uuid, amount: &str) -> Result<Uuid, sqlx::Error> {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO finance_matches (id, organization_id, debit_line_id, credit_line_id, amount, matched_by)
             VALUES ($1, $2, $3, $4, $5::numeric, $6)",
        )
        .bind(id)
        .bind(self.org)
        .bind(debit)
        .bind(credit)
        .bind(amount)
        .bind(self.user)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    async fn unmatch(&self, m: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE finance_matches SET undone_by = $2, undone_at = now(), undo_reason = 'cheque bounced'
             WHERE id = $1",
        )
        .bind(m)
        .bind(self.checker)
        .execute(&self.pool)
        .await
        .map(|_| ())
    }

    async fn due(&self, line: Uuid) -> String {
        sqlx::query_scalar("SELECT balance_due::text FROM finance_open_items WHERE line_id = $1")
            .bind(line)
            .fetch_one(&self.pool)
            .await
            .expect("open item")
    }

    /// A customer payment into M-Pesa: debit M-Pesa, credit the customer.
    fn payment(&self, amount: &'static str) -> Vec<Line<'static>> {
        vec![
            ("1010", Partner::None, amount, "0"),
            ("1100", Partner::Customer(self.customer), "0", amount),
        ]
    }

    async fn differences(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM finance_open_item_differences($1)")
            .bind(self.org)
            .fetch_one(&self.pool)
            .await
            .expect("differences")
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn matching_lowers_both_balances_and_never_past_zero(pool: PgPool) {
    let b = Books::new(pool).await;
    let invoice = b.post("2026-12-09", &b.invoice()).await.expect("invoice");
    let inv = b.line(invoice, "1100").await;
    let first = b
        .post("2026-12-10", &b.payment("5000.00"))
        .await
        .expect("payment");
    let pay1 = b.line(first, "1100").await;
    let second = b
        .post("2026-12-11", &b.payment("7000.00"))
        .await
        .expect("payment");
    let pay2 = b.line(second, "1100").await;

    b.matched(inv, pay1, "5000.00").await.expect("part paid");
    assert_eq!(
        (b.due(inv).await.as_str(), b.due(pay1).await.as_str()),
        ("6600.00", "0.00")
    );
    assert_eq!(
        constraint(b.matched(inv, pay2, "7000.00").await),
        "finance_open_items_within",
        "more than the invoice still owes"
    );
    b.matched(inv, pay2, "6600.00").await.expect("paid");
    assert_eq!(
        (b.due(inv).await.as_str(), b.due(pay2).await.as_str()),
        ("0.00", "400.00"),
        "400 on account"
    );
    assert_eq!(
        constraint(b.matched(inv, pay2, "0.001").await),
        "finance_matches_amount_check"
    );
    assert_eq!(b.differences().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_match_pairs_a_debit_and_a_credit_of_one_account_and_partner(pool: PgPool) {
    let b = Books::new(pool).await;
    let invoice = b.post("2026-12-09", &b.invoice()).await.expect("invoice");
    let inv = b.line(invoice, "1100").await;
    let other = customer(&b.pool, b.org, b.main, b.user, 2, "Lakeview Chemists").await;
    let theirs = b
        .post(
            "2026-12-10",
            &[
                ("1010", Partner::None, "100.00", "0"),
                ("1100", Partner::Customer(other), "0", "100.00"),
            ],
        )
        .await
        .expect("their payment");
    let bill = b
        .post(
            "2026-12-10",
            &[
                ("5000", Partner::None, "100.00", "0"),
                ("2100", Partner::Supplier(b.supplier), "0", "100.00"),
            ],
        )
        .await
        .expect("bill");
    let second_invoice = b.post("2026-12-10", &b.invoice()).await.expect("invoice");
    assert_eq!(
        constraint(b.matched(inv, b.line(theirs, "1100").await, "100.00").await),
        "finance_matches_same_partner"
    );
    assert_eq!(
        constraint(b.matched(inv, b.line(bill, "2100").await, "100.00").await),
        "finance_matches_same_partner"
    );
    assert_eq!(
        constraint(
            b.matched(inv, b.line(second_invoice, "1100").await, "100.00")
                .await
        ),
        "finance_matches_sides"
    );
    let not_open = b
        .matched(inv, b.line(invoice, "4000").await, "100.00")
        .await
        .expect_err("sales line");
    assert!(
        not_open
            .as_database_error()
            .is_some_and(|e| e.is_foreign_key_violation())
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn unmatching_restores_the_balances_once_and_keeps_the_history(pool: PgPool) {
    let b = Books::new(pool).await;
    let invoice = b.post("2026-12-09", &b.invoice()).await.expect("invoice");
    let inv = b.line(invoice, "1100").await;
    let payment = b
        .post("2026-12-10", &b.payment("11600.00"))
        .await
        .expect("payment");
    let pay = b.line(payment, "1100").await;
    let m = b.matched(inv, pay, "11600.00").await.expect("paid");
    b.unmatch(m).await.expect("unmatch");
    assert_eq!(
        (b.due(inv).await.as_str(), b.due(pay).await.as_str()),
        ("11600.00", "11600.00")
    );
    assert_eq!(
        constraint(b.unmatch(m).await),
        "finance_matches_fixed",
        "only once"
    );
    assert_eq!(
        constraint(
            sqlx::query("UPDATE finance_matches SET amount = 1 WHERE id = $1")
                .bind(m)
                .execute(&b.pool)
                .await
        ),
        "finance_matches_fixed"
    );
    assert_eq!(
        constraint(
            sqlx::query("DELETE FROM finance_matches WHERE id = $1")
                .bind(m)
                .execute(&b.pool)
                .await
        ),
        "finance_ledger_fixed"
    );
    b.matched(inv, pay, "11600.00")
        .await
        .expect("matched again");
    assert_eq!(b.differences().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_entry_with_matched_payments_is_unmatched_before_it_is_reversed(pool: PgPool) {
    let b = Books::new(pool).await;
    let c = Partner::Customer(b.customer);
    let invoice = b.post("2026-12-09", &b.invoice()).await.expect("invoice");
    let inv = b.line(invoice, "1100").await;
    let payment = b
        .post("2026-12-10", &b.payment("5000.00"))
        .await
        .expect("payment");
    let m = b
        .matched(inv, b.line(payment, "1100").await, "5000.00")
        .await
        .expect("part paid");
    let mirror: Vec<Line<'_>> = vec![
        ("1100", c, "0", "11600.00"),
        ("4000", Partner::None, "10000.00", "0"),
        ("2200", Partner::None, "1600.00", "0"),
    ];
    assert_eq!(
        constraint(b.reverse("2026-12-11", invoice, &mirror).await),
        "finance_entries_reversal_unmatched"
    );
    b.unmatch(m).await.expect("unmatch");
    let reversal = b
        .reverse("2026-12-11", invoice, &mirror)
        .await
        .expect("reverses");
    b.matched(inv, b.line(reversal, "1100").await, "11600.00")
        .await
        .expect("settled by its reversal");
    assert_eq!(b.due(inv).await, "0.00");
    assert_eq!(b.differences().await, 0);
}
