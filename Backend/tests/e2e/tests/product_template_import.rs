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
        Self {
            w,
            buyer: w
                .user("buyer@example.test", &["procurement_officer"], &[])
                .await,
            head: w.user("head@example.test", CATALOGUE_EDITOR, &[]).await,
        }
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

    /// Given and read in one request.
    async fn upload(&self, rows: &str) -> Value {
        self.upload_file(&format!("{HEADER}{rows}")).await
    }

    async fn upload_file(&self, file: &str) -> Value {
        let (status, run) =
            Call::post("/api/v1/imports?kind=product_template&file_name=products.csv")
                .token(&self.buyer.token)
                .csv(file.as_bytes())
                .send(&self.w.app)
                .await;
        assert_eq!(status, StatusCode::CREATED, "{run}");
        assert_eq!(run["status"], "parsed", "{run}");
        run
    }

    /// The step asked for and those that followed it by themselves, run as the worker would,
    /// in the order they ran.
    async fn ran(&self, asked: (StatusCode, Value)) -> Vec<Value> {
        let (status, step) = asked;
        assert_eq!(status, StatusCode::ACCEPTED, "{step}");
        let ran = self.w.run_jobs().await;
        let run = step["run_id"].as_str().expect("run_id");
        let page = self.get(&format!("/api/v1/imports/{run}/steps")).await;
        let mut steps = page["items"].as_array().expect("steps").clone();
        steps.truncate(ran);
        steps.reverse();
        assert_eq!(steps[0]["id"], step["id"]);
        assert!(steps.iter().all(|s| s["status"] == "done"), "{steps:?}");
        steps
    }

    /// Creates the products: the steps that ran.
    async fn create(&self, run: &Value) -> Vec<Value> {
        let path = format!("/api/v1/imports/{}/draft", id(run));
        let body = json!({"expected_version": run["version"]});
        let asked = self.post(&self.buyer, &path, body).await;
        self.ran(asked).await
    }

    async fn drafted(&self, run: &Value) -> Value {
        self.create(run).await[0]["draft_summary"].clone()
    }

    async fn steps(&self, user: &TestUser, run: &Value, step: &str) -> Vec<Value> {
        let path = format!("/api/v1/imports/{}/{step}", id(run));
        let asked = self.keyed(user, &path, json!({})).await;
        self.ran(asked).await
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

    async fn user_id(&self, user: &TestUser) -> Uuid {
        sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
            .bind(&user.email)
            .fetch_one(&self.w.pool)
            .await
            .expect("user")
    }

    async fn supplier(&self, code: &str, name: &str) -> Uuid {
        let body = json!({"code": code, "name": name, "synthetic": true});
        let (status, s) = self.keyed(&self.buyer, "/api/v1/suppliers", body).await;
        assert_eq!(status, StatusCode::CREATED, "{s}");
        id(&s).parse().expect("uuid")
    }
}

fn kinds(steps: &[Value]) -> Vec<&str> {
    steps
        .iter()
        .map(|s| s["step"].as_str().expect("step"))
        .collect()
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_filled_template_becomes_approved_stock_items_with_suppliers(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    let supplier = s.supplier("SYN01", "Synthetic Supplies Ltd").await;

    let run = s.upload(ROWS).await;
    assert_eq!(
        (
            &run["parse_summary"]["candidates"],
            &run["parse_summary"]["in_review"]
        ),
        (&json!(5), &json!(3))
    );
    assert_eq!(
        run["parse_summary"]["reasons"],
        json!({"example_row": 1, "unit_unknown": 1, "form_needs_review": 1})
    );
    assert_eq!(
        run["parse_summary"]["unmapped_forms"],
        json!([]),
        "the template's own forms need no mapping"
    );

    let created = s.create(&run).await;
    assert_eq!(
        kinds(&created),
        ["draft", "submit"],
        "sent for approval too"
    );
    assert_eq!(
        created[0]["draft_summary"],
        json!({"drafted": 5, "linked": 0, "in_review": 3, "created": {
            "manufacturer": 2, "brand": 3, "ingredient": 2, "formulation": 2,
            "product": 4, "sku": 5, "sku_uom": 5,
        }}),
        "SYN-1 and SYN-2 are one product in two packs"
    );

    assert_eq!(created[1]["batch"]["left_out"], json!([]));
    let own = s
        .keyed(
            &s.buyer,
            &format!("/api/v1/imports/{}/approve", id(&run)),
            json!({}),
        )
        .await;
    assert_eq!(own.0, StatusCode::FORBIDDEN, "a second person approves");
    let steps = s.steps(&s.head, &run, "approve").await;
    assert_eq!(kinds(&steps), ["approve", "link"], "suppliers follow");
    let (approved, linked) = (&steps[0], &steps[1]);
    assert_eq!(
        approved["requested_by"],
        s.user_id(&s.head).await.to_string()
    );
    assert_eq!(
        linked["requested_by"],
        s.user_id(&s.buyer).await.to_string(),
        "the approver may not keep suppliers; whoever created the products may"
    );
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
    let again = &s.steps(&s.buyer, &run, "link").await[0];
    assert_eq!(
        again["link_summary"],
        json!({"linked": 1, "already": 3, "without_supplier": 1, "not_linked": []})
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_later_file_finds_items_by_their_code(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    let first = s.upload(ROWS).await;
    s.drafted(&first).await;
    // Everything in this file is known: nothing to send for approval.
    let same = s
        .upload("SYN-1,Synbrand,Synthol,500 mg,Tablet,Box,100,Tablet,,,Synthetic Labs,\n")
        .await;
    assert_eq!(kinds(&s.create(&same).await), ["draft"]);

    // SYN-1 written differently is still SYN-1; SYN-8 is the same maker, brand and
    // medicine in a new pack; SYN-9 is SYN-4's very item under a new code.
    let next = s
        .upload(
            "syn-1,Synbrand Renamed,Synthol,250 mg,Tablet,Box,50,Tablet,,,Synthetic Labs,\n\
             SYN-8,synbrand,SYNTHOL,500mg,Tablet,Box,30,Tablets,,,SYNTHETIC LABS,\n\
             SYN-9,Combosyn,Synthol + Testine,200/40 mg per 5 ml,Syrup,Bottle,1,Bottle,,,,\n",
        )
        .await;
    let created = s.create(&next).await;
    assert_eq!(
        created[0]["draft_summary"],
        json!({"drafted": 1, "linked": 2, "in_review": 0, "created": {"sku": 1, "sku_uom": 1}})
    );
    assert_eq!(s.scalar::<i64>("SELECT count(*) FROM skus").await, 6);
    assert_eq!(
        s.scalar::<i64>("SELECT count(*) FROM catalogue_duplicate_flags")
            .await,
        0
    );
    // Only what this run drafted is its to submit: the first run's records are not.
    assert_eq!(
        created[1]["batch"]["reviewed"],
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
        .upload(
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
    let before = s.steps(&s.buyer, &run, "link").await;
    assert_eq!(
        reasons(&before[0]),
        ["UNVERIFIED_SKU", "SUPPLIER_AMBIGUOUS", "SUPPLIER_INACTIVE"]
    );
    let after = s.steps(&s.head, &run, "approve").await.remove(1);
    assert_eq!(after["link_summary"]["linked"], 1);
    assert_eq!(reasons(&after), ["SUPPLIER_AMBIGUOUS", "SUPPLIER_INACTIVE"]);

    // A link a person stopped is not started again, and the preferred supplier stays.
    sqlx::query("UPDATE supplier_items SET active = false")
        .execute(&w.pool)
        .await
        .expect("stopped");
    let stopped = s.steps(&s.buyer, &run, "link").await.remove(0);
    assert_eq!(stopped["link_summary"]["already"], 1);
    assert_eq!(
        s.scalar::<i64>("SELECT count(*) FROM supplier_items WHERE active")
            .await,
        0
    );
}

/// Neither the approver nor someone who has since lost the permission links suppliers.
#[sqlx::test(migrations = "../../migrations")]
async fn suppliers_are_linked_by_themselves_only_for_someone_who_still_may(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    s.supplier("SYN01", "Synthetic Supplies Ltd").await;
    let run = s.upload(ROWS).await;
    s.create(&run).await;
    sqlx::query(
        "DELETE FROM membership_roles r USING memberships m
         WHERE m.id = r.membership_id AND m.user_id = $1",
    )
    .bind(s.user_id(&s.buyer).await)
    .execute(&w.pool)
    .await
    .expect("roles removed");

    let path = format!("/api/v1/imports/{}/approve", id(&run));
    let (status, step) = s.keyed(&s.head, &path, json!({})).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{step}");
    assert_eq!(w.run_jobs().await, 1, "approved, and nothing after it");
    assert_eq!(
        s.scalar::<i64>("SELECT count(*) FROM skus WHERE status = 'approved'")
            .await,
        5
    );
    assert_eq!(
        s.scalar::<i64>("SELECT count(*) FROM supplier_items").await,
        0
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn cold_chain_is_kept_with_the_product(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    let header = HEADER.replace(
        "Main supplier",
        "Main supplier,\"Cold chain\n(keep in the fridge?)\"",
    );
    let run = s
        .upload_file(&format!(
            "{header}\
             SYN-1,Syn A,Synthol,1 mg,Tablet,Box,10,Tablet,,,,,Yes\n\
             SYN-2,Syn A,Synthol,1 mg,Tablet,Box,20,Tablet,,,,,Yes\n\
             SYN-3,Syn B,Synthol,1 mg,Tablet,Box,10,Tablet,,,,,No\n\
             SYN-4,Syn C,Synthol,1 mg,Tablet,Box,10,Tablet,,,,,Perhaps\n"
        ))
        .await;
    assert_eq!(
        run["parse_summary"]["reasons"],
        json!({"cold_chain_unreadable": 1})
    );
    s.create(&run).await;
    let cold: Vec<(String, i32)> = sqlx::query_as(
        "SELECT p.original_label, pp.version
         FROM product_profiles pp JOIN products p ON p.id = pp.product_id WHERE pp.cold_chain",
    )
    .fetch_all(&w.pool)
    .await
    .expect("profiles");
    assert_eq!(cold, [("Syn A".to_owned(), 1)], "once for its two packs");
    assert_eq!(
        s.scalar::<i64>(
            "SELECT count(*) FROM audit_events WHERE action = 'products.profile.updated'"
        )
        .await,
        1
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_draft_item_with_its_pack_keeps_its_base_unit(pool: PgPool) {
    let w = World::new(pool).await;
    let s = Staff::new(&w).await;
    let run = s
        .upload("SYN-1,Syn A,Synthol,1 mg,Tablet,Box,10,Tablet,,,,\n")
        .await;
    s.drafted(&run).await;
    let sku: Uuid = s.scalar("SELECT id FROM skus").await;
    let product: Uuid = s.scalar("SELECT product_id FROM skus").await;
    // Created products go straight for approval; the second person sends this one back.
    let (status, back) = s
        .keyed(
            &s.head,
            &format!("/api/v1/catalogue/skus/{sku}/reject"),
            json!({"comment": "wrong pack name"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{back}");
    let version = back["version"].clone();
    let change = |base: &str, presentation: &str| {
        Call::put(format!("/api/v1/catalogue/skus/{sku}"))
            .token(&s.buyer.token)
            .json(
                json!({"expected_version": version, "product_id": product, "base_unit": base,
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
            .contains("medina_products_template.xlsx")
    );
    let (status, run) = stage("template.xlsx", &body).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "the template itself is readable: {run}"
    );
    assert_eq!(
        (
            &run["row_count"],
            &run["parse_summary"]["candidates"],
            &run["parse_summary"]["in_review"]
        ),
        (&json!(3), &json!(0), &json!(3)),
        "its example rows are never loaded: {run}"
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

    let run = staff.upload(ROWS).await;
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
