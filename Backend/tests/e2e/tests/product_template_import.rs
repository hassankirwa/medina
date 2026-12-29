//! The filled-in product template over HTTP: read, drafted as brand, product, stock item and
//! pack, approved by a second person, then linked to suppliers. Synthetic files only: the
//! client's lists are confidential.

use std::time::Duration;

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const HEADER: &str = "Item code,\"BRAND NAME\n(name on the box)\",GENERIC NAME,STRENGTH,Form,\
Sold by the,Pieces in each,One piece is a,Buying price,VAT,Manufacturer,Main supplier\n";

/// Two brands of one medicine, one brand in two packs, a combination syrup with no maker,
/// a dressing, and rows a person must look at.
const ROWS: &str = "\
EXAMPLE 1,Panadol,Paracetamol,500 mg,Tablet,Box,100,Tablet,250,Exempt,Example Maker Ltd,Example Supplier Ltd\n\
SYN-1,Synbrand,Synthol,500 mg,Tablet,Box,100,Tablet,250,Exempt,Synthetic Labs,Synthetic Supplies Ltd\n\
SYN-2,Synbrand,Synthol,500 mg,Tablet,Box,10,Tablet,30,Exempt,Synthetic Labs,SYNTHETIC SUPPLIES LIMITED\n\
SYN-3,Otherbrand,Synthol,500 mg,Tablet,Box,100,Tablet,240,Exempt,Other Labs,Nobody Known Ltd\n\
SYN-4,Combosyn,Synthol + Testine,200 mg/40 mg per 5 ml,Syrup,Bottle,1,Bottle,90,16%,,\n\
SYN-5,Syndress,,6 x 10 cm,Not a medicine,Piece,1,Piece,80,Not sure,,Synthetic Supplies Ltd\n\
SYN-6,Synbrand,Synthol,500,Tablet,Box,100,Tablet,,,,\n\
SYN-7,Powdersyn,Synthol,1 g,Powder,Sachet,1,Sachet,,,,\n";

struct Staff<'a> {
    w: &'a World,
    /// Drafts, stages and keeps suppliers.
    buyer: TestUser,
    /// Approves; holds no supplier permission.
    head: TestUser,
}

impl<'a> Staff<'a> {
    async fn new(w: &'a World) -> Self {
        let staff = Self {
            w,
            buyer: w
                .user("buyer@example.test", &["procurement_officer"], &[])
                .await,
            head: w.user("head@example.test", CATALOGUE_EDITOR, &[]).await,
        };
        for (wording, form, release) in [
            ("Tablet", "tablet", "immediate"),
            ("Syrup", "syrup", "not_applicable"),
        ] {
            staff
                .mapping(
                    json!({"wording": wording, "outcome": "medicine", "dosage_form": form,
                                "route": "oral", "release_type": release}),
                )
                .await;
        }
        staff
            .mapping(json!({"wording": "Not a medicine", "outcome": "other"}))
            .await;
        staff
    }

    async fn mapping(&self, body: Value) {
        let (status, m) = self
            .keyed(&self.buyer, "/api/v1/imports/form-mappings", body)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{m}");
        let (status, m) = self
            .post(
                &self.head,
                &format!("/api/v1/imports/form-mappings/{}/approve", id(&m)),
                json!({"expected_version": 1}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{m}");
    }

    async fn post(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        Call::post(path)
            .token(&user.token)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn keyed(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        Call::post(path)
            .token(&user.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = Call::get(path)
            .token(&self.buyer.token)
            .send(&self.w.app)
            .await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    async fn upload(&self, rows: &str) -> Value {
        let (status, run) =
            Call::post("/api/v1/imports?kind=product_template&file_name=products.csv")
                .token(&self.buyer.token)
                .csv(format!("{HEADER}{rows}").as_bytes())
                .send(&self.w.app)
                .await;
        assert_eq!(status, StatusCode::CREATED, "{run}");
        run
    }

    async fn parsed(&self, rows: &str) -> Value {
        let run = self.upload(rows).await;
        let path = format!("/api/v1/imports/{}/parse", id(&run));
        let (status, run) = self
            .post(
                &self.buyer,
                &path,
                json!({"expected_version": run["version"]}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{run}");
        run
    }

    /// The queued step, run as the worker would.
    async fn finished(&self, asked: (StatusCode, Value)) -> Value {
        let (status, step) = asked;
        assert_eq!(status, StatusCode::ACCEPTED, "{step}");
        assert_eq!(self.w.run_jobs().await, 1);
        let run = step["run_id"].as_str().expect("run_id");
        let done = self
            .get(&format!("/api/v1/imports/{run}/steps/{}", id(&step)))
            .await;
        assert_eq!(done["status"], "done", "{done}");
        done
    }

    async fn drafted(&self, run: &Value) -> Value {
        let path = format!("/api/v1/imports/{}/draft", id(run));
        let body = json!({"expected_version": run["version"]});
        let asked = self.post(&self.buyer, &path, body).await;
        self.finished(asked).await["draft_summary"].clone()
    }

    async fn step(&self, user: &TestUser, run: &Value, step: &str) -> Value {
        let path = format!("/api/v1/imports/{}/{step}", id(run));
        let asked = self.keyed(user, &path, json!({})).await;
        self.finished(asked).await
    }

    async fn supplier(&self, code: &str, name: &str) -> Uuid {
        let body = json!({"code": code, "name": name, "synthetic": true});
        let (status, s) = self.keyed(&self.buyer, "/api/v1/suppliers", body).await;
        assert_eq!(status, StatusCode::CREATED, "{s}");
        id(&s).parse().expect("uuid")
    }

    async fn scalar<T>(&self, sql: &str) -> T
    where
        T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
    {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .fetch_one(&self.w.pool)
            .await
            .expect("query")
    }
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_filled_template_becomes_approved_stock_items_with_suppliers(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    let supplier = s.supplier("SYN01", "Synthetic Supplies Ltd").await;

    let run = s.parsed(ROWS).await;
    assert_eq!(
        (
            &run["parse_summary"]["candidates"],
            &run["parse_summary"]["in_review"]
        ),
        (&json!(5), &json!(3))
    );
    assert_eq!(
        run["parse_summary"]["reasons"],
        json!({"example_row": 1, "unit_unknown": 1, "form_unmapped": 1})
    );
    assert_eq!(
        run["parse_summary"]["unmapped_forms"],
        json!([{"wording": "Powder", "rows": 1}])
    );

    assert_eq!(
        s.drafted(&run).await,
        json!({"drafted": 5, "linked": 0, "in_review": 3, "created": {
            "manufacturer": 2, "brand": 3, "ingredient": 2, "formulation": 2,
            "product": 4, "sku": 5, "sku_uom": 5,
        }}),
        "SYN-1 and SYN-2 are one product in two packs"
    );

    let submitted = s.step(&s.buyer, &run, "submit").await;
    assert_eq!(submitted["batch"]["left_out"], json!([]), "{submitted}");
    let own = s
        .keyed(
            &s.buyer,
            &format!("/api/v1/imports/{}/approve", id(&run)),
            json!({}),
        )
        .await;
    assert_eq!(own.0, StatusCode::FORBIDDEN, "a second person approves");
    let approved = s.step(&s.head, &run, "approve").await;
    assert_eq!(
        approved["batch"]["left_out"],
        json!([]),
        "one approval is enough: parents first"
    );
    assert_eq!(approved["batch"]["reviewed"]["sku_uom"], 5);

    let items: Vec<(String, String, String, String, i32, bool, bool)> = sqlx::query_as(
        "SELECT k.legacy_code, s.display_label, s.base_unit, u.unit_code, u.numerator,
                u.can_sell, u.can_purchase
         FROM import_row_records k
         JOIN skus s ON s.id = k.record_id AND s.status = 'approved'
         JOIN sku_uoms u ON u.sku_id = s.id AND u.status = 'approved'
         WHERE k.entity = 'sku' ORDER BY k.legacy_code",
    )
    .fetch_all(&w.pool)
    .await
    .expect("items");
    let row = |code: &str, label: &str, base: &str, unit: &str, n| {
        (
            code.to_owned(),
            label.to_owned(),
            base.to_owned(),
            unit.to_owned(),
            n,
            true,
            true,
        )
    };
    assert_eq!(
        items,
        [
            row(
                "SYN-1",
                "Synbrand (Synthol 500 mg tablet), Box of 100 tablets",
                "tablet",
                "box",
                100
            ),
            row(
                "SYN-2",
                "Synbrand (Synthol 500 mg tablet), Box of 10 tablets",
                "tablet",
                "box",
                10
            ),
            row(
                "SYN-3",
                "Otherbrand (Synthol 500 mg tablet), Box of 100 tablets",
                "tablet",
                "box",
                100
            ),
            row(
                "SYN-4",
                "Combosyn (Synthol 200 mg/5 mL + Testine 40 mg/5 mL syrup), Bottle",
                "bottle",
                "bottle",
                1
            ),
            row("SYN-5", "Syndress 6 x 10 cm, Piece", "piece", "piece", 1),
        ]
    );

    let linked = s.step(&s.buyer, &run, "link").await;
    let summary = &linked["link_summary"];
    assert_eq!(
        (
            &summary["linked"],
            &summary["already"],
            &summary["without_supplier"]
        ),
        (&json!(3), &json!(0), &json!(1)),
        "Ltd and LIMITED are one name: {summary}"
    );
    assert_eq!(summary["not_linked"][0]["code"], "SYN-3");
    assert_eq!(summary["not_linked"][0]["reason"], "SUPPLIER_NOT_FOUND");
    assert_eq!(summary["not_linked"][1], Value::Null);
    assert_eq!(
        (&linked["batch"], &linked["draft_summary"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(
        s.scalar::<i64>(&format!(
            "SELECT count(*) FROM supplier_items WHERE supplier_id = '{supplier}' AND preferred"
        ))
        .await,
        3
    );
    assert_eq!(
        s.scalar::<i64>(
            "SELECT count(*) FROM audit_events WHERE action = 'procurement.supplier_item.created'"
        )
        .await,
        3
    );

    // The missing supplier is added and the step asked for again.
    s.supplier("SYN02", "Nobody Known").await;
    let again = s.step(&s.buyer, &run, "link").await;
    assert_eq!(
        again["link_summary"],
        json!({"linked": 1, "already": 3, "without_supplier": 1, "not_linked": []})
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_later_file_finds_items_by_their_code(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    let first = s.parsed(ROWS).await;
    s.drafted(&first).await;

    // SYN-1 written differently is still SYN-1; SYN-8 is the same maker, brand and
    // medicine in a new pack; SYN-9 is SYN-4's very item under a new code.
    let next = s
        .parsed(
            "syn-1,Synbrand Renamed,Synthol,250 mg,Tablet,Box,50,Tablet,,,Synthetic Labs,\n\
             SYN-8,synbrand,SYNTHOL,500mg,Tablet,Box,30,Tablets,,,SYNTHETIC LABS,\n\
             SYN-9,Combosyn,Synthol + Testine,200/40 mg per 5 ml,Syrup,Bottle,1,Bottle,,,,\n",
        )
        .await;
    assert_eq!(
        s.drafted(&next).await,
        json!({"drafted": 1, "linked": 2, "in_review": 0, "created": {"sku": 1, "sku_uom": 1}})
    );
    assert_eq!(s.scalar::<i64>("SELECT count(*) FROM skus").await, 6);
    assert_eq!(
        s.scalar::<i64>("SELECT count(*) FROM catalogue_duplicate_flags")
            .await,
        0
    );
    // Only what this run drafted is its to submit: the first run's records are not.
    let submitted = s.step(&s.buyer, &next, "submit").await;
    assert_eq!(
        submitted["batch"]["reviewed"],
        json!({"sku": 1, "sku_uom": 1})
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn suppliers_are_linked_only_to_approved_items_and_only_when_certain(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    s.supplier("SYN01", "Synthetic Supplies Ltd").await;
    s.supplier("TWIN1", "Twin Supplies").await;
    s.supplier("TWIN2", "Twin Supplies Limited").await;
    let gone = s.supplier("GONE1", "Gone Supplies").await;
    sqlx::query("UPDATE suppliers SET active = false WHERE id = $1")
        .bind(gone)
        .execute(&w.pool)
        .await
        .expect("deactivated");
    let run = s
        .parsed(
            "SYN-1,Syn A,Synthol,1 mg,Tablet,Box,10,Tablet,,,,Synthetic Supplies Ltd\n\
             SYN-2,Syn B,Synthol,1 mg,Tablet,Box,10,Tablet,,,,Twin Supplies\n\
             SYN-3,Syn C,Synthol,1 mg,Tablet,Box,10,Tablet,,,,Gone Supplies\n",
        )
        .await;
    let link = format!("/api/v1/imports/{}/link", id(&run));
    let (status, early) = s.keyed(&s.buyer, &link, json!({})).await;
    assert_eq!(
        (status, early["code"].as_str()),
        (StatusCode::CONFLICT, Some("INVALID_STATE")),
        "nothing drafted yet"
    );
    s.drafted(&run).await;
    let (status, _) = s.keyed(&s.head, &link, json!({})).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "needs the supplier permission"
    );

    let reasons = |step: &Value| {
        step["link_summary"]["not_linked"]
            .as_array()
            .expect("list")
            .iter()
            .map(|r| r["reason"].as_str().expect("reason").to_owned())
            .collect::<Vec<_>>()
    };
    let before = s.step(&s.buyer, &run, "link").await;
    assert_eq!(
        reasons(&before),
        ["UNVERIFIED_SKU", "SUPPLIER_AMBIGUOUS", "SUPPLIER_INACTIVE"]
    );
    s.step(&s.buyer, &run, "submit").await;
    s.step(&s.head, &run, "approve").await;
    let after = s.step(&s.buyer, &run, "link").await;
    assert_eq!(after["link_summary"]["linked"], 1);
    assert_eq!(reasons(&after), ["SUPPLIER_AMBIGUOUS", "SUPPLIER_INACTIVE"]);

    // A link a person stopped is not started again, and the preferred supplier stays.
    sqlx::query("UPDATE supplier_items SET active = false")
        .execute(&w.pool)
        .await
        .expect("stopped");
    let stopped = s.step(&s.buyer, &run, "link").await;
    assert_eq!(stopped["link_summary"]["already"], 1);
    assert_eq!(
        s.scalar::<i64>("SELECT count(*) FROM supplier_items WHERE active")
            .await,
        0
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_draft_item_with_its_pack_keeps_its_base_unit(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    let run = s
        .parsed("SYN-1,Syn A,Synthol,1 mg,Tablet,Box,10,Tablet,,,,\n")
        .await;
    s.drafted(&run).await;
    let sku: Uuid = s.scalar("SELECT id FROM skus").await;
    let product: Uuid = s.scalar("SELECT product_id FROM skus").await;
    let change = |base: &str, presentation: &str| {
        Call::put(format!("/api/v1/catalogue/skus/{sku}"))
            .token(&s.buyer.token)
            .json(
                json!({"expected_version": 1, "product_id": product, "base_unit": base,
                         "presentation": presentation}),
            )
            .send(&w.app)
    };
    let (status, refused) = change("capsule", "Box of 10 tablets").await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::CONFLICT, Some("BASE_UNIT_LOCKED")),
        "{refused}"
    );
    let (status, renamed) = change("tablet", "Box of 10 coated tablets").await;
    assert_eq!(status, StatusCode::OK, "{renamed}");

    // By hand, a unit still waits for its SKU to be approved.
    let (status, refused) = s
        .keyed(
            &s.buyer,
            "/api/v1/catalogue/uoms",
            json!({"sku_id": sku, "unit_code": "strip", "numerator": 5, "denominator": 1,
                   "can_sell": true, "can_purchase": false, "order_multiple": 1}),
        )
        .await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::CONFLICT, Some("INCOMPLETE_RECORD")),
        "{refused}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_the_template_is_accepted_as_one(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    let stage = |name: &str, bytes: &[u8]| {
        Call::post(format!(
            "/api/v1/imports?kind=product_template&file_name={name}"
        ))
        .token(&s.buyer.token)
        .bytes("application/octet-stream", bytes)
        .send(&w.app)
    };
    let (status, refused) = stage("list.csv", b"Name,Price\nx,1\n").await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::CONFLICT, Some("MISSING_COLUMNS"))
    );
    let (status, _) = stage("list.xlsx", b"not a workbook").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, headers, body) = Call::get("/api/v1/imports/product-template")
        .token(&s.buyer.token)
        .send_raw(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers["content-disposition"]
            .to_str()
            .expect("text")
            .contains("product-import-template.csv")
    );
    let (status, run) = stage("template.csv", &body).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "the template itself is readable: {run}"
    );

    // Another list has no suppliers to link.
    let (status, run) = Call::post("/api/v1/imports?kind=manufacturer_list&file_name=m.csv")
        .token(&s.buyer.token)
        .csv(b"Code,Name\nM1,Synthetic Labs\n")
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    let (status, refused) = s
        .keyed(
            &s.buyer,
            &format!("/api/v1/imports/{}/link", id(&run)),
            json!({}),
        )
        .await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::CONFLICT, Some("INVALID_STATE"))
    );
}

/// PostgreSQL has room for a few thousand locks in all, so a file must not take one for
/// each record it drafts. One lock stands for all, and waits for anyone adding a record.
#[sqlx::test(migrations = "../../migrations")]
async fn drafting_takes_one_lock_and_waits_for_other_writers(pool: PgPool) {
    let w = World::new(pool).await;
    let staff = Staff::new(&w).await;
    sqlx::raw_sql(
        "CREATE TABLE seen_locks (n bigint NOT NULL);
         CREATE FUNCTION see_locks() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             INSERT INTO seen_locks
             SELECT count(*) FROM pg_locks
             WHERE locktype = 'advisory' AND pid = pg_backend_pid();
             RETURN NULL;
         END $$;
         CREATE CONSTRAINT TRIGGER see_locks AFTER UPDATE ON import_runs
             DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
             WHEN (NEW.status = 'drafted') EXECUTE FUNCTION see_locks();",
    )
    .execute(&w.pool)
    .await
    .expect("a trigger that counts locks at the commit");

    let run = staff.parsed(ROWS).await;
    // Someone adding a record by hand, not yet committed.
    let mut other = w.pool.begin().await.expect("begin");
    sqlx::query(
        "SELECT pg_advisory_xact_lock_shared(
                    hashtextextended('catalogue-identities:' || organization_id, 0))
         FROM import_runs",
    )
    .execute(&mut *other)
    .await
    .expect("lock");
    let draft = staff.drafted(&run);
    tokio::pin!(draft);
    let waited = tokio::time::timeout(Duration::from_secs(1), &mut draft).await;
    assert!(waited.is_err(), "the import did not wait");
    other.commit().await.expect("commit");
    assert_eq!(draft.await["drafted"], 5);

    let locks: i64 = staff.scalar("SELECT max(n) FROM seen_locks").await;
    assert_eq!(locks, 1);
}
