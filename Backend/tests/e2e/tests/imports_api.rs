//! Imports over HTTP (increment 2d.R5, ADR 0011): upload, mappings, parse, draft and
//! batch review, the last two queued for the worker (2d.R7). Synthetic files only: the
//! client's lists are confidential.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const LIST: &[u8] =
    b"Product / SKU,generic_name (INN),strength_value,strength_unit,dosage_form\r\n\
Synthol 10mg Tabs,Synthol,10,MG,Tablet\r\n\
Combo Tabs,Synthol + Testine,500 / 125,MG,Tablet\r\n\
Test Syringe,N/A,10,ML,Medical Supply / Device\r\n\
Testine Drops,Testine,1,MG,Drops\r\n";

struct Steward<'a> {
    w: &'a World,
    user: TestUser,
}

impl Steward<'_> {
    async fn upload(&self, kind: &str, bytes: &[u8]) -> (StatusCode, Value) {
        Call::post(format!("/api/v1/imports?kind={kind}&file_name=list.csv"))
            .token(&self.user.token)
            .csv(bytes)
            .send(&self.w.app)
            .await
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        Call::get(path)
            .token(&self.user.token)
            .send(&self.w.app)
            .await
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        Call::post(path)
            .token(&self.user.token)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn keyed(&self, path: &str, body: Value) -> (StatusCode, Value) {
        Call::post(path)
            .token(&self.user.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await
    }

    /// Runs the queued step as the worker would, then reads it back.
    async fn finished(&self, step: &Value) -> Value {
        assert_eq!(step["status"], "queued", "{step}");
        assert_eq!(self.w.run_jobs().await, 1, "one job per step");
        let (status, done) = self
            .get(&format!(
                "/api/v1/imports/{}/steps/{}",
                step["run_id"].as_str().expect("run_id"),
                id(step)
            ))
            .await;
        assert_eq!(status, StatusCode::OK, "{done}");
        done
    }

    async fn step(&self, run: &Value, step: &str) -> (StatusCode, Value) {
        self.post(
            &format!("/api/v1/imports/{}/{step}", id(run)),
            json!({"expected_version": run["version"]}),
        )
        .await
    }
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

async fn stewards(w: &World) -> (Steward<'_>, Steward<'_>) {
    let main = [w.main.id];
    (
        Steward {
            w,
            user: w
                .user("maker@example.test", &["catalogue_steward"], &main)
                .await,
        },
        Steward {
            w,
            user: w
                .user("checker@example.test", &["catalogue_steward"], &main)
                .await,
        },
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_product_list_goes_from_upload_to_approved_drafts(pool: PgPool) {
    let w = World::new(pool).await;
    let (maker, checker) = stewards(&w).await;

    let (status, run) = maker.upload("catalogue_list", LIST).await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    assert_eq!(
        (run["status"].as_str(), run["row_count"].as_i64()),
        (Some("staged"), Some(4))
    );
    let (status, again) = maker.upload("catalogue_list", LIST).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the same file returns its first run"
    );
    assert_eq!(again["id"], run["id"]);
    let (_, rows) = maker
        .get(&format!("/api/v1/imports/{}/rows", id(&run)))
        .await;
    assert_eq!(
        (&rows["items"][0]["parsed"], &rows["items"][0]["candidate"]),
        (&json!(false), &Value::Null),
        "rows are kept as read until parsed"
    );
    let (status, page) = maker.get("/api/v1/imports").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["id"], run["id"]);

    // Mappings: proposed by one steward, approved by another.
    for (wording, body) in [
        (
            "Tablet",
            json!({"wording": "Tablet", "outcome": "medicine", "dosage_form": "tablet",
                   "route": "oral", "release_type": "immediate"}),
        ),
        (
            "Medical Supply / Device",
            json!({"wording": "Medical Supply / Device", "outcome": "device"}),
        ),
    ] {
        let (status, mapping) = maker.keyed("/api/v1/imports/form-mappings", body).await;
        assert_eq!(status, StatusCode::CREATED, "{wording}: {mapping}");
        assert_eq!(mapping["status"], "proposed");
        let approve = format!("/api/v1/imports/form-mappings/{}/approve", id(&mapping));
        let version = json!({"expected_version": mapping["version"]});
        let (status, refused) = maker.post(&approve, version.clone()).await;
        assert_eq!(
            (status, refused["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("SELF_APPROVAL"))
        );
        let (status, approved) = checker.post(&approve, version).await;
        assert_eq!(status, StatusCode::OK, "{approved}");
        assert_eq!(approved["status"], "approved");
    }
    let (status, _) = maker
        .keyed(
            "/api/v1/imports/form-mappings",
            json!({"wording": "Tablet / Capsule", "outcome": "review"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, all) = maker.get("/api/v1/imports/form-mappings").await;
    assert_eq!(all["items"].as_array().map(Vec::len), Some(3));
    let (_, mappings) = maker
        .get("/api/v1/imports/form-mappings?status=approved")
        .await;
    assert_eq!(mappings["items"].as_array().map(Vec::len), Some(2));
    assert_eq!(mappings["items"][0]["route"], "oral");

    let (status, parsed) = maker.step(&run, "parse").await;
    assert_eq!(status, StatusCode::OK, "{parsed}");
    assert_eq!(parsed["status"], "parsed");
    assert_eq!(parsed["parse_summary"]["candidates"], 3);
    assert_eq!(
        parsed["parse_summary"]["unmapped_forms"],
        json!([{"wording": "Drops", "rows": 1}])
    );
    let (status, rows) = maker
        .get(&format!(
            "/api/v1/imports/{}/rows?reason=form_unmapped",
            id(&run)
        ))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rows["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(rows["items"][0]["row_number"], 4);
    assert_eq!(rows["items"][0]["cells"][0], "Testine Drops");
    let (_, rows) = maker
        .get(&format!("/api/v1/imports/{}/rows?limit=1", id(&run)))
        .await;
    assert_eq!(rows["items"][0]["candidate"]["kind"], "medicine");
    assert_eq!(rows["items"][0]["parsed"], true);
    assert_eq!(rows["next_after"], 1);

    // Drafting is queued: the request answers at once, the worker drafts.
    let (status, asked) = maker.step(&parsed, "draft").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{asked}");
    assert_eq!(
        (&asked["step"], &asked["run_id"], &asked["requested_by"]),
        (&json!("draft"), &run["id"], &run["created_by"])
    );
    let (_, still) = maker.get(&format!("/api/v1/imports/{}", id(&run))).await;
    assert_eq!(
        still["status"], "parsed",
        "nothing drafted before the worker runs"
    );
    let (status, busy) = maker.step(&parsed, "draft").await;
    assert_eq!(
        (status, busy["code"].as_str()),
        (StatusCode::CONFLICT, Some("STEP_IN_PROGRESS"))
    );
    let drafted = maker.finished(&asked).await;
    assert_eq!(drafted["status"], "done", "{drafted}");
    assert!(drafted["finished_at"].is_string());
    assert_eq!(
        drafted["draft_summary"],
        json!({"drafted": 3, "linked": 0, "in_review": 1,
               "created": {"formulation": 2, "ingredient": 2, "product": 3}})
    );
    assert_eq!(
        (&drafted["batch"], &drafted["error"]),
        (&Value::Null, &Value::Null)
    );
    let (_, now) = maker.get(&format!("/api/v1/imports/{}", id(&run))).await;
    assert_eq!(now["status"], "drafted");

    let batch = |step: &str| format!("/api/v1/imports/{}/{step}", id(&run));
    let (status, asked) = maker.keyed(&batch("submit"), json!({})).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{asked}");
    let submitted = maker.finished(&asked).await;
    assert_eq!(submitted["batch"]["reviewed"]["product"], 3, "{submitted}");
    let (status, asked) = maker.keyed(&batch("approve"), json!({})).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let own = maker.finished(&asked).await;
    assert_eq!(own["batch"]["left_out"][0]["code"], "SELF_APPROVAL");
    let (_, asked) = checker.keyed(&batch("approve"), json!({})).await;
    let approved = checker.finished(&asked).await;
    assert_eq!(
        approved["batch"]["reviewed"],
        json!({"formulation": 2, "ingredient": 2, "product": 3})
    );
    assert_eq!(approved["batch"]["left_out"], json!([]));
    let (status, steps) = maker
        .get(&format!("/api/v1/imports/{}/steps?limit=2", id(&run)))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        steps["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|s| s["id"].clone())
            .collect::<Vec<_>>(),
        [approved["id"].clone(), own["id"].clone()],
        "newest first"
    );
    assert!(steps["next_cursor"].is_string());

    // The approved products are ordinary catalogue records, manufacturer unverified.
    let (_, products) = maker
        .get("/api/v1/catalogue/products?status=approved")
        .await;
    let products = products["items"].as_array().expect("items").clone();
    assert_eq!(products.len(), 3);
    assert!(
        products
            .iter()
            .all(|p| p["manufacturer_verified"] == json!(false))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn imports_are_for_stewards_of_the_organization(pool: PgPool) {
    let w = World::new(pool).await;
    let (maker, _) = stewards(&w).await;
    let agent = Steward {
        w: &w,
        user: w
            .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
            .await,
    };
    let stranger = Steward {
        w: &w,
        user: w
            .user_in(
                &w.other_org,
                "steward@other.test",
                &["catalogue_steward"],
                &[w.other_branch.id],
            )
            .await,
    };
    let (status, _) = agent.upload("catalogue_list", LIST).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = agent.get("/api/v1/imports").await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (_, run) = maker
        .upload("manufacturer_list", b"Code,Name\nM1,Synthetic Labs\n")
        .await;
    assert_eq!(run["kind"], "manufacturer_list");
    let (status, body) = stranger.get(&format!("/api/v1/imports/{}", id(&run))).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("NOT_FOUND"))
    );

    // Steps check the version, and the order of steps.
    let stale = json!({"id": run["id"], "version": 99});
    let (status, body) = maker.step(&stale, "parse").await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("VERSION_CONFLICT"))
    );
    let (status, body) = maker.step(&run, "draft").await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("INVALID_STATE"))
    );
    let submit = format!("/api/v1/imports/{}/submit", id(&run));
    let (status, body) = maker.post(&submit, json!({})).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("VALIDATION_FAILED")),
        "batch steps need an Idempotency-Key"
    );
    let (status, body) = maker.keyed(&submit, json!({})).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("INVALID_STATE"))
    );
    let (status, body) = stranger
        .get(&format!("/api/v1/imports/{}/steps", id(&run)))
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("NOT_FOUND"))
    );
    let (status, _) = maker
        .get(&format!(
            "/api/v1/imports/{}/steps/{}",
            id(&run),
            Uuid::new_v4()
        ))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = agent
        .get(&format!("/api/v1/imports/{}/steps", id(&run)))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = maker
        .keyed(&format!("/api/v1/imports/{}/publish", id(&run)), json!({}))
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "an unknown step, as for unknown paths"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn uploads_are_csv_up_to_the_file_limit(pool: PgPool) {
    let w = World::new(pool).await;
    let (maker, _) = stewards(&w).await;

    let (status, body) = maker.upload("legacy_stock", LIST).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = maker.upload("catalogue_list", b"Name\n\xff\xfe\n").await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("NOT_UTF8"))
    );

    // Larger than the 256 KiB JSON limit: files have their own (20 MiB).
    let mut big = b"Product,Generic Name,Strength Value,Strength Unit,Dosage Form\n".to_vec();
    for i in 0..12_000 {
        big.extend_from_slice(format!("Synthetic {i},Synthol,{i},MG,Tablet\n").as_bytes());
    }
    assert!(big.len() > 256 * 1024);
    let (status, run) = maker.upload("catalogue_list", &big).await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    assert_eq!(run["row_count"], 12_000);
    let (status, body) = maker
        .upload("catalogue_list", &vec![b'a'; 20 * 1024 * 1024 + 1])
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::PAYLOAD_TOO_LARGE, Some("PAYLOAD_TOO_LARGE"))
    );
}
