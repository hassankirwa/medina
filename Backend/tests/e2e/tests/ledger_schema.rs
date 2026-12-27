//! Database guards of the stock ledger (migration `stock_ledger`, ADR 0012).
//!
//! These write SQL directly, bypassing the application, to prove the rules hold for any
//! writer: balances kept from entries and never negative, posted history fixed, posting rules
//! checked at commit, site scope, exact conversions, batches, and concurrent issues.

use std::sync::Arc;

use medina_e2e::World;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

struct Ledger {
    pool: PgPool,
    org: Uuid,
    user: Uuid,
    main: Uuid,
    br_a: Uuid,
    main_store: Uuid,
    main_bin: Uuid,
    br_a_store: Uuid,
    other_store: Uuid,
    sku: Uuid,
    other_sku: Uuid,
}

/// One line of a posting: location, batch, bucket, signed base quantity.
type Line<'a> = (Uuid, Uuid, &'a str, i64);

fn constraint(result: Result<impl std::fmt::Debug, sqlx::Error>) -> String {
    let error = result.expect_err("refused");
    error
        .as_database_error()
        .and_then(|e| e.constraint())
        .unwrap_or_else(|| panic!("no constraint: {error}"))
        .to_owned()
}

impl Ledger {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let user = Uuid::now_v7();
        sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, 'poster@example.test', 'Poster')")
            .bind(user)
            .execute(&pool)
            .await
            .expect("user");
        let org = w.org.id.as_uuid();
        let other_org = w.other_org.id.as_uuid();
        let location = |org: Uuid, branch: Uuid, code: &'static str, kind: &'static str| {
            let pool = pool.clone();
            async move {
                let id = Uuid::now_v7();
                sqlx::query(
                    "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
                     VALUES ($1, $2, $3, $4, $4, $5::location_type)",
                )
                .bind(id)
                .bind(org)
                .bind(branch)
                .bind(code)
                .bind(kind)
                .execute(&pool)
                .await
                .expect("location");
                id
            }
        };
        let main = w.main.id.as_uuid();
        let br_a = w.br_a.id.as_uuid();
        let main_store = location(org, main, "MAIN.STORE", "store").await;
        let main_bin = location(org, main, "MAIN.BIN1", "bin").await;
        let br_a_store = location(org, br_a, "BR-A.STORE", "store").await;
        let other_store =
            location(other_org, w.other_branch.id.as_uuid(), "O.STORE", "store").await;
        let mut ledger = Self {
            pool,
            org,
            user,
            main,
            br_a,
            main_store,
            main_bin,
            br_a_store,
            other_store,
            sku: Uuid::nil(),
            other_sku: Uuid::nil(),
        };
        ledger.sku = ledger.new_sku("Synthetic Swab A").await;
        ledger.other_sku = ledger.new_sku("Synthetic Swab B").await;
        ledger
    }

    /// A synthetic SKU counted in capsules (its review state does not matter to the ledger's
    /// tables; the posting service checks it).
    async fn new_sku(&self, name: &str) -> Uuid {
        let product = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO products (id, organization_id, product_kind, name, original_label,
                 display_label, identity_key, created_by, updated_by)
             VALUES ($1, $2, 'other', $3, $3, $3, 'key-' || $1, $4, $4)",
        )
        .bind(product)
        .bind(self.org)
        .bind(name)
        .bind(self.user)
        .execute(&self.pool)
        .await
        .expect("product");
        let sku = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO skus (id, organization_id, product_id, base_unit, presentation,
                 display_label, identity_key, created_by, updated_by)
             VALUES ($1, $2, $3, 'capsule', 'Box', $4, 'key-' || $1, $5, $5)",
        )
        .bind(sku)
        .bind(self.org)
        .bind(product)
        .bind(name)
        .bind(self.user)
        .execute(&self.pool)
        .await
        .expect("sku");
        sku
    }

    async fn batch(
        &self,
        sku: Uuid,
        lot: &str,
        expires: &str,
        precision: &str,
    ) -> Result<Uuid, sqlx::Error> {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO batches (id, organization_id, sku_id, lot_number, expires_on,
                 expiry_precision, created_by)
             VALUES ($1, $2, $3, $4, $5::date, $6::expiry_precision, $7)",
        )
        .bind(id)
        .bind(self.org)
        .bind(sku)
        .bind(lot)
        .bind(expires)
        .bind(precision)
        .bind(self.user)
        .execute(&self.pool)
        .await
        .map(|_| id)
    }

    /// A batch of the main SKU that expires in 2099.
    async fn fresh_batch(&self, lot: &str) -> Uuid {
        self.batch(self.sku, lot, "2099-12-31", "day")
            .await
            .expect("batch")
    }

    async fn posting(
        &self,
        tx: &mut PgConnection,
        site: Uuid,
        kind: &str,
        reason: Option<&str>,
        reverses: Option<Uuid>,
    ) -> Result<Uuid, sqlx::Error> {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO inventory_postings (id, organization_id, branch_id, kind, source_type,
                 source_id, reason, reverses_posting_id, posted_by)
             VALUES ($1, $2, $3, $4::posting_kind, $5, $6, $7, $8, $9)",
        )
        .bind(id)
        .bind(self.org)
        .bind(site)
        .bind(kind)
        .bind(if reverses.is_some() {
            "posting_reversal"
        } else {
            "test"
        })
        .bind(reverses.unwrap_or_else(Uuid::now_v7))
        .bind(reason)
        .bind(reverses)
        .bind(self.user)
        .execute(&mut *tx)
        .await
        .map(|_| id)
    }

    async fn entry(
        &self,
        tx: &mut PgConnection,
        posting: Uuid,
        line_no: i16,
        site: Uuid,
        (location, batch, bucket, quantity): Line<'_>,
    ) -> Result<(), sqlx::Error> {
        let sku: Uuid = sqlx::query_scalar("SELECT sku_id FROM batches WHERE id = $1")
            .bind(batch)
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO inventory_entries (posting_id, line_no, organization_id, branch_id,
                 location_id, sku_id, batch_id, bucket, quantity, entered_quantity, entered_unit,
                 factor_numerator, factor_denominator)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8::stock_bucket, $9, abs($9), 'capsule', 1, 1)",
        )
        .bind(posting)
        .bind(line_no)
        .bind(self.org)
        .bind(site)
        .bind(location)
        .bind(sku)
        .bind(batch)
        .bind(bucket)
        .bind(quantity)
        .execute(&mut *tx)
        .await
        .map(|_| ())
    }

    /// One posting with its lines, committed: the rules are checked at commit.
    async fn post_full(
        &self,
        site: Uuid,
        kind: &str,
        reason: Option<&str>,
        reverses: Option<Uuid>,
        lines: &[Line<'_>],
    ) -> Result<Uuid, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let id = self.posting(&mut tx, site, kind, reason, reverses).await?;
        for (n, line) in lines.iter().enumerate() {
            self.entry(&mut tx, id, n as i16 + 1, site, *line).await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    async fn post(&self, kind: &str, lines: &[Line<'_>]) -> Result<Uuid, sqlx::Error> {
        let reason = matches!(kind, "adjustment").then_some("Synthetic correction");
        self.post_full(self.main, kind, reason, None, lines).await
    }

    async fn balance(&self, location: Uuid, batch: Uuid, bucket: &str) -> Option<i64> {
        sqlx::query_scalar(
            "SELECT quantity FROM stock_balances
             WHERE location_id = $1 AND batch_id = $2 AND bucket = $3::stock_bucket",
        )
        .bind(location)
        .bind(batch)
        .bind(bucket)
        .fetch_optional(&self.pool)
        .await
        .expect("balance")
    }

    async fn differences(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM stock_ledger_differences($1)")
            .bind(self.org)
            .fetch_one(&self.pool)
            .await
            .expect("reconciliation")
    }

    async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .fetch_one(&self.pool)
            .await
            .expect("count")
    }

    async fn site_seqs(&self, site: Uuid) -> Vec<i64> {
        sqlx::query_scalar(
            "SELECT site_seq FROM inventory_postings WHERE branch_id = $1 ORDER BY site_seq",
        )
        .bind(site)
        .fetch_all(&self.pool)
        .await
        .expect("seqs")
    }

    async fn exec(&self, sql: &str) -> Result<(), sqlx::Error> {
        sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
            .execute(&self.pool)
            .await
            .map(|_| ())
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn balances_follow_the_entries_and_sites_number_their_postings(pool: PgPool) {
    let l = Ledger::new(pool).await;
    let lot = l.fresh_batch("SYN-001").await;

    l.post("receipt", &[(l.main_store, lot, "available", 10)])
        .await
        .expect("receipt");
    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(10));
    l.post("issue", &[(l.main_store, lot, "available", -4)])
        .await
        .expect("issue");
    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(6));

    // Quarantine and available are separate balances of the same batch.
    l.post("receipt", &[(l.main_store, lot, "quarantine", 5)])
        .await
        .expect("receipt to quarantine");
    // Releasing to available takes a quality decision (warehouse Phase 4); a hold does not.
    let release = l
        .post(
            "bucket_move",
            &[
                (l.main_store, lot, "quarantine", -2),
                (l.main_store, lot, "available", 2),
            ],
        )
        .await
        .expect_err("a release without a quality decision")
        .to_string();
    assert!(release.contains("only by a quality decision"), "{release}");
    l.post(
        "bucket_move",
        &[
            (l.main_store, lot, "quarantine", -2),
            (l.main_store, lot, "on_hold", 2),
        ],
    )
    .await
    .expect("hold");
    assert_eq!(l.balance(l.main_store, lot, "on_hold").await, Some(2));
    assert_eq!(l.balance(l.main_store, lot, "quarantine").await, Some(3));

    // Taking everything leaves a zero balance, still traceable to its last posting.
    l.post("issue", &[(l.main_store, lot, "available", -6)])
        .await
        .expect("issue all");
    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(0));

    // Each site numbers its own postings from 1.
    l.post_full(
        l.br_a,
        "receipt",
        None,
        None,
        &[(l.br_a_store, lot, "available", 1)],
    )
    .await
    .expect("branch receipt");
    assert_eq!(l.site_seqs(l.main).await, [1, 2, 3, 4, 5]);
    assert_eq!(l.site_seqs(l.br_a).await, [1]);
    assert_eq!(l.differences().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn stock_never_goes_below_zero_and_a_refused_posting_leaves_nothing(pool: PgPool) {
    let l = Ledger::new(pool).await;
    let lot = l.fresh_batch("SYN-002").await;
    let other = l.fresh_batch("SYN-003").await;
    l.post("receipt", &[(l.main_store, lot, "available", 6)])
        .await
        .expect("receipt");

    assert_eq!(
        constraint(
            l.post("issue", &[(l.main_store, lot, "available", -7)])
                .await
        ),
        "stock_balances_not_negative"
    );
    // Stock never held there, or never held in that bucket or batch.
    for line in [
        (l.main_bin, lot, "available", -1),
        (l.main_store, other, "available", -1),
        (l.main_store, lot, "damaged", -1),
    ] {
        assert_eq!(
            constraint(l.post("adjustment", &[line]).await),
            "stock_balances_not_negative",
            "{line:?}"
        );
    }
    // A posting whose second line fails leaves its first line undone too.
    assert_eq!(
        constraint(
            l.post(
                "issue",
                &[
                    (l.main_store, lot, "available", -6),
                    (l.main_bin, lot, "available", -1),
                ],
            )
            .await
        ),
        "stock_balances_not_negative"
    );
    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(6));
    assert_eq!(l.count("inventory_postings").await, 1);
    assert_eq!(l.count("inventory_entries").await, 1);
    // No number was used up by the refused postings.
    l.post("issue", &[(l.main_store, lot, "available", -6)])
        .await
        .expect("issue");
    assert_eq!(l.site_seqs(l.main).await, [1, 2]);
    assert_eq!(l.differences().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn posted_history_is_fixed_and_balances_change_only_through_postings(pool: PgPool) {
    let l = Ledger::new(pool).await;
    let lot = l.fresh_batch("SYN-004").await;
    let posting = l
        .post("receipt", &[(l.main_store, lot, "available", 3)])
        .await
        .expect("receipt");

    for sql in [
        format!("UPDATE inventory_postings SET reason = 'edited' WHERE id = '{posting}'"),
        format!("DELETE FROM inventory_postings WHERE id = '{posting}'"),
        format!("UPDATE inventory_entries SET quantity = 30 WHERE posting_id = '{posting}'"),
        format!("DELETE FROM inventory_entries WHERE posting_id = '{posting}'"),
        "TRUNCATE inventory_entries CASCADE".to_owned(),
        "TRUNCATE inventory_postings CASCADE".to_owned(),
        "TRUNCATE stock_balances".to_owned(),
    ] {
        assert_eq!(
            constraint(l.exec(&sql).await),
            "stock_ledger_fixed",
            "{sql}"
        );
    }
    for sql in [
        format!("UPDATE stock_balances SET quantity = 300 WHERE batch_id = '{lot}'"),
        format!("DELETE FROM stock_balances WHERE batch_id = '{lot}'"),
        format!(
            "INSERT INTO stock_balances (organization_id, branch_id, location_id, sku_id, batch_id,
                 bucket, quantity, last_posting_id)
             VALUES ('{}', '{}', '{}', '{}', '{lot}', 'quarantine', 5, '{posting}')",
            l.org, l.main, l.main_bin, l.sku
        ),
        format!(
            "UPDATE site_posting_sequences SET last_seq = 9 WHERE branch_id = '{}'",
            l.main
        ),
        format!(
            "DELETE FROM site_posting_sequences WHERE branch_id = '{}'",
            l.main
        ),
    ] {
        assert_eq!(
            constraint(l.exec(&sql).await),
            "stock_ledger_projection",
            "{sql}"
        );
    }
    assert_eq!(
        constraint(
            l.exec(&format!(
                "UPDATE batches SET lot_number = 'X' WHERE id = '{lot}'"
            ))
            .await
        ),
        "batches_fixed"
    );

    // An entry cannot be added to a posting already committed, even a valid-looking one.
    let mut tx = l.pool.begin().await.expect("tx");
    assert_eq!(
        constraint(
            l.entry(
                &mut tx,
                posting,
                2,
                l.main,
                (l.main_bin, lot, "available", 100)
            )
            .await
        ),
        "inventory_entries_with_posting"
    );
    drop(tx);
    // Nor to another posting of the same transaction once a newer one is open.
    let mut tx = l.pool.begin().await.expect("tx");
    let first = l
        .posting(&mut tx, l.main, "receipt", None, None)
        .await
        .expect("first");
    l.posting(&mut tx, l.main, "receipt", None, None)
        .await
        .expect("second");
    assert_eq!(
        constraint(
            l.entry(&mut tx, first, 1, l.main, (l.main_bin, lot, "available", 1))
                .await
        ),
        "inventory_entries_with_posting"
    );
    drop(tx);

    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(3));
    assert_eq!(l.differences().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn each_kind_of_posting_keeps_its_rules_at_commit(pool: PgPool) {
    let l = Ledger::new(pool).await;
    let lot = l.fresh_batch("SYN-005").await;
    l.post("receipt", &[(l.main_store, lot, "quarantine", 10)])
        .await
        .expect("receipt");

    let rules = "inventory_postings_rules";
    for (kind, lines) in [
        (
            "receipt",
            vec![
                (l.main_store, lot, "available", 5),
                (l.main_store, lot, "quarantine", -1),
            ],
        ),
        ("receipt", vec![(l.main_store, lot, "damaged", 1)]),
        ("issue", vec![(l.main_store, lot, "quarantine", -1)]),
        ("issue", vec![(l.main_store, lot, "available", 1)]),
        // A move that loses a unit, and one that moves it to another location.
        (
            "bucket_move",
            vec![
                (l.main_store, lot, "quarantine", -2),
                (l.main_store, lot, "available", 1),
            ],
        ),
        (
            "bucket_move",
            vec![
                (l.main_store, lot, "quarantine", -2),
                (l.main_bin, lot, "quarantine", 2),
            ],
        ),
        ("issue", vec![]),
    ] {
        assert_eq!(
            constraint(l.post(kind, &lines).await),
            rules,
            "{kind} {lines:?}"
        );
    }
    assert_eq!(
        constraint(
            l.post_full(
                l.main,
                "adjustment",
                None,
                None,
                &[(l.main_store, lot, "damaged", 1)]
            )
            .await
        ),
        "inventory_postings_reason_required"
    );
    l.post(
        "adjustment",
        &[
            (l.main_store, lot, "quarantine", -1),
            (l.main_store, lot, "damaged", 1),
        ],
    )
    .await
    .expect("an adjustment may add and remove");
    assert_eq!(l.balance(l.main_store, lot, "quarantine").await, Some(9));

    // An expired batch: received only into quarantine, never issued or made available.
    let expired = l
        .batch(l.sku, "SYN-OLD", "2020-01-01", "month")
        .await
        .expect("expired batch");
    for (kind, line) in [
        ("receipt", (l.main_store, expired, "available", 1)),
        ("adjustment", (l.main_store, expired, "available", 1)),
    ] {
        assert_eq!(constraint(l.post(kind, &[line]).await), rules, "{kind}");
    }
    l.post("receipt", &[(l.main_store, expired, "quarantine", 4)])
        .await
        .expect("expired stock may be received into quarantine");
    // Expired on its expiry date (the site's local date), usable the day before.
    let dated = |lot: &'static str, days: i32| {
        let l = &l;
        async move {
            let id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO batches (id, organization_id, sku_id, lot_number, expires_on,
                     expiry_precision, created_by)
                 VALUES ($1, $2, $3, $4, (now() AT TIME ZONE 'Africa/Nairobi')::date + $5, 'day', $6)",
            )
            .bind(id)
            .bind(l.org)
            .bind(l.sku)
            .bind(lot)
            .bind(days)
            .bind(l.user)
            .execute(&l.pool)
            .await
            .expect("dated batch");
            id
        }
    };
    let today = dated("SYN-TODAY", 0).await;
    let tomorrow = dated("SYN-TOMORROW", 1).await;
    assert_eq!(
        constraint(
            l.post("receipt", &[(l.main_store, today, "available", 1)])
                .await
        ),
        rules
    );
    l.post("receipt", &[(l.main_store, tomorrow, "available", 1)])
        .await
        .expect("usable until its expiry date");
    assert_eq!(
        constraint(
            l.post(
                "bucket_move",
                &[
                    (l.main_store, expired, "quarantine", -1),
                    (l.main_store, expired, "available", 1)
                ],
            )
            .await
        ),
        rules
    );
    l.post(
        "bucket_move",
        &[
            (l.main_store, expired, "quarantine", -4),
            (l.main_store, expired, "expired", 4),
        ],
    )
    .await
    .expect("expired stock moves to the expired bucket");
    assert_eq!(l.differences().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_reversal_negates_one_posting_once(pool: PgPool) {
    let l = Ledger::new(pool).await;
    let lot = l.fresh_batch("SYN-006").await;
    let receipt = l
        .post(
            "receipt",
            &[
                (l.main_store, lot, "available", 7),
                (l.main_bin, lot, "quarantine", 2),
            ],
        )
        .await
        .expect("receipt");
    let reason = Some("Received twice by mistake");

    // Partial, wrong-sided, or extra lines are refused.
    for lines in [
        vec![(l.main_store, lot, "available", -7)],
        vec![
            (l.main_store, lot, "available", -7),
            (l.main_bin, lot, "quarantine", 2),
        ],
        vec![
            (l.main_store, lot, "available", -7),
            (l.main_bin, lot, "quarantine", -2),
            (l.main_bin, lot, "available", 1),
        ],
    ] {
        assert_eq!(
            constraint(
                l.post_full(l.main, "reversal", reason, Some(receipt), &lines)
                    .await
            ),
            "inventory_postings_rules",
            "{lines:?}"
        );
    }
    assert_eq!(
        constraint(
            l.post_full(
                l.main,
                "reversal",
                None,
                Some(receipt),
                &[(l.main_store, lot, "available", -7)]
            )
            .await
        ),
        "inventory_postings_reason_required"
    );
    let exact = [
        (l.main_store, lot, "available", -7),
        (l.main_bin, lot, "quarantine", -2),
    ];
    let reversal = l
        .post_full(l.main, "reversal", reason, Some(receipt), &exact)
        .await
        .expect("reversal");
    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(0));
    assert_eq!(l.balance(l.main_bin, lot, "quarantine").await, Some(0));

    assert_eq!(
        constraint(
            l.post_full(l.main, "reversal", reason, Some(receipt), &exact)
                .await
        ),
        "inventory_postings_source_once"
    );
    let undo = [
        (l.main_store, lot, "available", 7),
        (l.main_bin, lot, "quarantine", 2),
    ];
    assert_eq!(
        constraint(
            l.post_full(l.main, "reversal", reason, Some(reversal), &undo)
                .await
        ),
        "inventory_postings_rules"
    );
    // Another site cannot reverse it.
    assert!(
        l.post_full(
            l.br_a,
            "reversal",
            reason,
            Some(receipt),
            &[(l.br_a_store, lot, "available", -1)]
        )
        .await
        .is_err()
    );
    // Only a reversal names a reversed posting.
    assert_eq!(
        constraint(
            l.post_full(
                l.main,
                "adjustment",
                reason,
                Some(receipt),
                &[(l.main_store, lot, "damaged", 1)]
            )
            .await
        ),
        "inventory_postings_reversal_names_one"
    );
    assert_eq!(l.differences().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn entries_stay_in_their_site_sku_and_organization(pool: PgPool) {
    let l = Ledger::new(pool).await;
    let lot = l.fresh_batch("SYN-007").await;
    let other_lot = l
        .batch(l.other_sku, "SYN-007", "2099-12-31", "day")
        .await
        .expect("the same lot text on another SKU is another batch");

    // A branch location in a main posting, another organization's location.
    for location in [l.br_a_store, l.other_store] {
        assert_eq!(
            constraint(l.post("receipt", &[(location, lot, "available", 1)]).await),
            "inventory_entries_organization_id_branch_id_location_id_fkey"
        );
    }
    // An entry claiming another site than its posting's.
    let mut tx = l.pool.begin().await.expect("tx");
    let posting = l
        .posting(&mut tx, l.main, "receipt", None, None)
        .await
        .expect("posting");
    assert_eq!(
        constraint(
            l.entry(
                &mut tx,
                posting,
                1,
                l.br_a,
                (l.br_a_store, lot, "available", 1)
            )
            .await
        ),
        "inventory_entries_organization_id_branch_id_posting_id_fkey"
    );
    drop(tx);
    // A batch of another SKU than the entry's.
    let mut tx = l.pool.begin().await.expect("tx");
    let posting = l
        .posting(&mut tx, l.main, "receipt", None, None)
        .await
        .expect("posting");
    let wrong = sqlx::query(
        "INSERT INTO inventory_entries (posting_id, line_no, organization_id, branch_id,
             location_id, sku_id, batch_id, bucket, quantity, entered_quantity, entered_unit,
             factor_numerator, factor_denominator)
         VALUES ($1, 1, $2, $3, $4, $5, $6, 'available', 1, 1, 'capsule', 1, 1)",
    )
    .bind(posting)
    .bind(l.org)
    .bind(l.main)
    .bind(l.main_store)
    .bind(l.sku)
    .bind(other_lot)
    .execute(&mut *tx)
    .await;
    assert_eq!(
        constraint(wrong),
        "inventory_entries_organization_id_sku_id_batch_id_fkey"
    );
    drop(tx);
    assert_eq!(l.count("inventory_postings").await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_entry_keeps_what_was_entered_and_its_exact_factor(pool: PgPool) {
    let l = Ledger::new(pool).await;
    let lot = l.fresh_batch("SYN-008").await;
    let pack = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO sku_uoms (id, organization_id, sku_id, unit_code, conversion_version,
             numerator, denominator, can_sell, can_purchase, created_by, updated_by)
         VALUES ($1, $2, $3, 'pack', 1, 100, 1, true, true, $4, $4)",
    )
    .bind(pack)
    .bind(l.org)
    .bind(l.sku)
    .bind(l.user)
    .execute(&l.pool)
    .await
    .expect("pack unit");
    let entry = |quantity: i64, entered: i64, uom: Option<Uuid>, numerator: i32, sku: Uuid| {
        let l = &l;
        async move {
            let mut tx = l.pool.begin().await?;
            let posting = l.posting(&mut tx, l.main, "receipt", None, None).await?;
            sqlx::query(
                "INSERT INTO inventory_entries (posting_id, line_no, organization_id, branch_id,
                     location_id, sku_id, batch_id, bucket, quantity, entered_quantity,
                     entered_unit, sku_uom_id, factor_numerator, factor_denominator)
                 VALUES ($1, 1, $2, $3, $4, $5, $6, 'available', $7, $8, 'pack', $9, $10, 1)",
            )
            .bind(posting)
            .bind(l.org)
            .bind(l.main)
            .bind(l.main_store)
            .bind(sku)
            .bind(lot)
            .bind(quantity)
            .bind(entered)
            .bind(uom)
            .bind(numerator)
            .execute(&mut *tx)
            .await?;
            tx.commit().await
        }
    };
    entry(200, 2, Some(pack), 100, l.sku)
        .await
        .expect("2 packs of 100 are 200 capsules");
    assert_eq!(
        constraint(entry(201, 2, Some(pack), 100, l.sku).await),
        "inventory_entries_exact_conversion"
    );
    assert_eq!(
        constraint(entry(4, 2, None, 2, l.sku).await),
        "inventory_entries_base_unit_factor"
    );
    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(200));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_lot_is_one_batch_per_sku_with_a_readable_expiry(pool: PgPool) {
    let l = Ledger::new(pool).await;
    l.fresh_batch("syn  009").await;
    assert_eq!(
        constraint(l.batch(l.sku, " SYN 009 ", "2098-01-01", "month").await),
        "batches_one_lot_per_sku"
    );
    l.batch(l.sku, "SYN009", "2099-12-31", "day")
        .await
        .expect("a lot without the space is a different lot");
    assert_eq!(
        constraint(l.batch(l.sku, "SYN-010", "2099-12-31", "month").await),
        "batches_month_expiry_first_day"
    );
    let made_after = sqlx::query(
        "INSERT INTO batches (id, organization_id, sku_id, lot_number, expires_on,
             expiry_precision, manufactured_on, created_by)
         VALUES ($1, $2, $3, 'SYN-011', '2027-01-01', 'month', '2027-02-01', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(l.org)
    .bind(l.sku)
    .bind(l.user)
    .execute(&l.pool)
    .await;
    assert_eq!(constraint(made_after), "batches_made_before_expiry");
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_issues_never_take_more_than_there_is(pool: PgPool) {
    let l = Arc::new(Ledger::new(pool).await);
    let lot = l.fresh_batch("SYN-012").await;
    l.post("receipt", &[(l.main_store, lot, "available", 5)])
        .await
        .expect("receipt");

    // One issue holds the balance; a second waits for it, then finds too little.
    let mut first = l.pool.begin().await.expect("tx");
    let posting = l
        .posting(&mut first, l.main, "issue", None, None)
        .await
        .expect("posting");
    l.entry(
        &mut first,
        posting,
        1,
        l.main,
        (l.main_store, lot, "available", -3),
    )
    .await
    .expect("first issue");
    let waiting = {
        let l = Arc::clone(&l);
        tokio::spawn(async move {
            l.post("issue", &[(l.main_store, lot, "available", -3)])
                .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(
        !waiting.is_finished(),
        "the second issue waits for the first"
    );
    first.commit().await.expect("first commits");
    assert_eq!(
        constraint(waiting.await.expect("task")),
        "stock_balances_not_negative"
    );
    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(2));

    // Many at once: exactly as many succeed as there are units.
    l.post("receipt", &[(l.main_store, lot, "available", 3)])
        .await
        .expect("receipt");
    let tasks: Vec<_> = (0..12)
        .map(|_| {
            let l = Arc::clone(&l);
            tokio::spawn(async move {
                l.post("issue", &[(l.main_store, lot, "available", -1)])
                    .await
            })
        })
        .collect();
    let mut issued = 0;
    for task in tasks {
        match task.await.expect("task") {
            Ok(_) => issued += 1,
            Err(e) => assert_eq!(
                e.as_database_error().and_then(|d| d.constraint()),
                Some("stock_balances_not_negative"),
                "{e}"
            ),
        }
    }
    assert_eq!(issued, 5);
    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(0));
    let seqs = l.site_seqs(l.main).await;
    assert_eq!(seqs, (1..=seqs.len() as i64).collect::<Vec<_>>(), "no gaps");
    assert_eq!(l.differences().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn fulfilment_postings_move_stock_shelf_to_staging_to_transit_to_the_customer(pool: PgPool) {
    // Plan `sales-delivery` G1 and ADR 0016: a pick moves available stock into the site's
    // DISPATCH staging, a sales dispatch moves it into transit, a delivery issues it from
    // transit, and a return brings it back to staging or to quarantine or damaged.
    let l = Ledger::new(pool).await;
    let lot = l.fresh_batch("SYN-PICK").await;
    let location = |code: &'static str, kind: &'static str| {
        let pool = l.pool.clone();
        let (org, main) = (l.org, l.main);
        async move {
            let id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
                 VALUES ($1, $2, $3, $4, $4, $5::location_type)",
            )
            .bind(id)
            .bind(org)
            .bind(main)
            .bind(code)
            .bind(kind)
            .execute(&pool)
            .await
            .map(|_| id)
        }
    };
    let staging = location("MAIN.DISPATCH", "dispatch")
        .await
        .expect("dispatch");
    let transit = location("MAIN.TRANSIT", "transit").await.expect("transit");
    let second = location("MAIN.DISPATCH2", "dispatch").await;
    assert!(second.is_err(), "one staging location per site");
    l.post("receipt", &[(l.main_store, lot, "available", 10)])
        .await
        .expect("receipt");

    let rules = "inventory_postings_rules";
    for (kind, lines) in [
        // Staging is reached only by picking.
        ("receipt", vec![(staging, lot, "available", 1)]),
        (
            "bucket_move",
            vec![
                (l.main_store, lot, "available", -1),
                (staging, lot, "available", 1),
            ],
        ),
        // A pick: available only, off the shelf, into staging, nothing lost.
        (
            "sales_pick",
            vec![
                (l.main_store, lot, "available", -2),
                (staging, lot, "quarantine", 2),
            ],
        ),
        (
            "sales_pick",
            vec![
                (l.main_store, lot, "available", -2),
                (l.main_bin, lot, "available", 2),
            ],
        ),
        (
            "sales_pick",
            vec![
                (l.main_store, lot, "available", -2),
                (staging, lot, "available", 1),
            ],
        ),
        (
            "sales_pick",
            vec![
                (l.main_store, lot, "available", -1),
                (transit, lot, "available", 1),
            ],
        ),
        // A dispatch leaves from staging only.
        (
            "sales_dispatch",
            vec![
                (l.main_store, lot, "available", -1),
                (transit, lot, "available", 1),
            ],
        ),
        // A delivery issues from transit only.
        ("sales_delivery", vec![(l.main_store, lot, "available", -1)]),
    ] {
        assert_eq!(
            constraint(l.post(kind, &lines).await),
            rules,
            "{kind} {lines:?}"
        );
    }

    let pick = l
        .post(
            "sales_pick",
            &[
                (l.main_store, lot, "available", -4),
                (staging, lot, "available", 4),
            ],
        )
        .await
        .expect("pick");
    assert_eq!(l.balance(staging, lot, "available").await, Some(4));
    // Staging is not sellable, and nothing is reserved there.
    let sellable: bool = sqlx::query_scalar("SELECT location_sellable($1)")
        .bind(staging)
        .fetch_one(&l.pool)
        .await
        .expect("sellable");
    assert!(!sellable);
    assert_eq!(
        constraint(
            l.post_full(
                l.main,
                "reversal",
                Some("Picked in error"),
                Some(pick),
                &[
                    (l.main_store, lot, "available", 4),
                    (staging, lot, "available", -4),
                ],
            )
            .await
        ),
        rules,
        "a pick is settled through its order"
    );
    // An issue from staging is refused; staged stock leaves by dispatch.
    assert_eq!(
        constraint(l.post("issue", &[(staging, lot, "available", -1)]).await),
        rules
    );
    l.post(
        "sales_dispatch",
        &[
            (staging, lot, "available", -4),
            (transit, lot, "available", 4),
        ],
    )
    .await
    .expect("dispatch");
    // A return goes to staging as available, or to the store as quarantine or damaged.
    for lines in [
        vec![
            (transit, lot, "available", -1),
            (l.main_store, lot, "available", 1),
        ],
        vec![
            (transit, lot, "available", -1),
            (staging, lot, "damaged", 1),
        ],
    ] {
        assert_eq!(
            constraint(l.post("delivery_return", &lines).await),
            rules,
            "{lines:?}"
        );
    }
    l.post(
        "delivery_return",
        &[
            (transit, lot, "available", -1),
            (staging, lot, "available", 1),
        ],
    )
    .await
    .expect("back to staging");
    l.post(
        "delivery_return",
        &[
            (transit, lot, "available", -1),
            (l.main_store, lot, "damaged", 1),
        ],
    )
    .await
    .expect("damaged");
    assert_eq!(
        constraint(
            l.post("sales_delivery", &[(transit, lot, "available", 1)])
                .await
        ),
        rules
    );
    l.post("sales_delivery", &[(transit, lot, "available", -2)])
        .await
        .expect("delivered");
    assert_eq!(l.balance(transit, lot, "available").await.unwrap_or(0), 0);
    assert_eq!(l.balance(staging, lot, "available").await, Some(1));
    assert_eq!(l.balance(l.main_store, lot, "damaged").await, Some(1));
    assert_eq!(l.balance(l.main_store, lot, "available").await, Some(6));
    assert_eq!(l.differences().await, 0);
}
