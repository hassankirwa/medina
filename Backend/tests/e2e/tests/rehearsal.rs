//! Rehearsal of a catalogue list import on a real file (increment 2d.R6, ADR 0011).
//!
//! Not part of the test suite: it is ignored, and runs only when asked for, against the
//! throwaway database `sqlx::test` creates. The file and the mapping proposals are read
//! from paths outside the repository and are never copied into it; the test prints
//! counts and timings only, never a cell of the file.
//!
//! ```sh
//! MEDINA_REHEARSAL_FILE=/path/list.csv MEDINA_REHEARSAL_MAPPINGS=/path/mappings.csv \
//!   cargo test -p medina-e2e --test rehearsal -- --ignored --nocapture
//! ```
//!
//! The mappings file is a CSV with the header
//! `wording,outcome,dosage_form,route,release_type,…`, no commas inside cells. Each
//! mapping is proposed by one test steward and approved by another, as a real steward
//! would after checking them.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct Steward<'a> {
    w: &'a World,
    user: TestUser,
}

impl Steward<'_> {
    async fn send(&self, call: Call<'_>) -> Value {
        let (status, body) = call.token(&self.user.token).send(&self.w.app).await;
        assert!(status.is_success(), "{status}: {}", body["code"]);
        body
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        self.send(Call::post(path).json(body)).await
    }

    /// The step, once the worker has run it; it must be done.
    async fn done(&self, run_path: &str, step: &Value) -> Value {
        let done = self
            .send(Call::get(format!(
                "{run_path}/steps/{}",
                step["id"].as_str().expect("id")
            )))
            .await;
        assert_eq!(done["status"], "done", "{}", done["error"]["code"]);
        done
    }

    async fn keyed(&self, path: &str, body: Value) -> Value {
        self.send(
            Call::post(path)
                .idempotency(&Uuid::new_v4().to_string())
                .json(body),
        )
        .await
    }
}

fn mapping(header: &[&str], line: &str) -> Value {
    let cells: Vec<&str> = line.split(',').map(str::trim).collect();
    let cell = |name: &str| {
        header
            .iter()
            .position(|h| *h == name)
            .and_then(|i| cells.get(i))
            .filter(|v| !v.is_empty())
            .map(|v| json!(v))
            .unwrap_or(Value::Null)
    };
    json!({
        "wording": cell("wording"),
        "outcome": cell("outcome"),
        "dosage_form": cell("dosage_form"),
        "route": cell("route"),
        "release_type": cell("release_type"),
    })
}

fn codes(left_out: &Value) -> BTreeMap<String, usize> {
    let mut codes = BTreeMap::new();
    for item in left_out.as_array().into_iter().flatten() {
        *codes
            .entry(format!("{}/{}", item["entity"], item["code"]))
            .or_insert(0) += 1;
    }
    codes
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "rehearsal on a real file: set MEDINA_REHEARSAL_FILE and MEDINA_REHEARSAL_MAPPINGS"]
async fn rehearse_a_catalogue_list(pool: PgPool) {
    let (Ok(file), Ok(mappings)) = (
        std::env::var("MEDINA_REHEARSAL_FILE"),
        std::env::var("MEDINA_REHEARSAL_MAPPINGS"),
    ) else {
        eprintln!("MEDINA_REHEARSAL_FILE or MEDINA_REHEARSAL_MAPPINGS not set: nothing to do");
        return;
    };
    let bytes = std::fs::read(&file).expect("the rehearsal file");
    let mappings = std::fs::read_to_string(&mappings).expect("the mappings file");

    // The production default (`API_REQUEST_TIMEOUT_SECS`), not the tests' 10 seconds.
    let mut w = World::new(pool.clone()).await;
    w.app = app_with_timeout(pool, Duration::from_secs(30));
    let main = [w.main.id];
    let maker = Steward {
        w: &w,
        user: w
            .user("maker@example.test", &["catalogue_steward"], &main)
            .await,
    };
    let checker = Steward {
        w: &w,
        user: w
            .user("checker@example.test", &["catalogue_steward"], &main)
            .await,
    };
    let started = Instant::now();
    let mut timings = Vec::new();
    let mut lap = |step: &'static str, since: Instant| {
        eprintln!("{step}: {} ms", since.elapsed().as_millis());
        timings.push((step, since.elapsed()));
    };

    let t = Instant::now();
    let mut lines = mappings.lines();
    let header: Vec<&str> = lines
        .next()
        .expect("a header")
        .split(',')
        .map(str::trim)
        .collect();
    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let body = mapping(&header, line);
        *outcomes
            .entry(body["outcome"].as_str().unwrap_or("?").to_owned())
            .or_insert(0) += 1;
        let proposed = maker.keyed("/api/v1/imports/form-mappings", body).await;
        checker
            .post(
                &format!(
                    "/api/v1/imports/form-mappings/{}/approve",
                    proposed["id"].as_str().expect("id")
                ),
                json!({"expected_version": proposed["version"]}),
            )
            .await;
    }
    lap("mappings", t);

    let t = Instant::now();
    let (status, run) = Call::post("/api/v1/imports?kind=catalogue_list&file_name=rehearsal.csv")
        .token(&maker.user.token)
        .csv(&bytes)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{}", run["code"]);
    lap("stage", t);
    let run_path = format!("/api/v1/imports/{}", run["id"].as_str().expect("id"));

    let t = Instant::now();
    let parsed = maker
        .post(
            &format!("{run_path}/parse"),
            json!({"expected_version": run["version"]}),
        )
        .await;
    lap("parse", t);

    // Each long step: the request only queues it; the worker (run here) takes it.
    let t = Instant::now();
    let asked = maker
        .post(
            &format!("{run_path}/draft"),
            json!({"expected_version": parsed["version"]}),
        )
        .await;
    lap("draft request", t);
    let t = Instant::now();
    w.run_jobs().await;
    lap("draft worker", t);
    let drafted = maker.done(&run_path, &asked).await;

    let t = Instant::now();
    let asked = maker.keyed(&format!("{run_path}/submit"), json!({})).await;
    lap("submit request", t);
    let t = Instant::now();
    w.run_jobs().await;
    lap("submit worker", t);
    let submitted = maker.done(&run_path, &asked).await["batch"].clone();

    let t = Instant::now();
    let asked = checker
        .keyed(&format!("{run_path}/approve"), json!({}))
        .await;
    lap("approve request", t);
    let t = Instant::now();
    w.run_jobs().await;
    lap("approve worker", t);
    let approved = checker.done(&run_path, &asked).await["batch"].clone();

    let summary = &parsed["parse_summary"];
    let unmapped = summary["unmapped_forms"].as_array().map_or(0, Vec::len);
    println!("== rehearsal (counts only) ==");
    println!("rows: {}", run["row_count"]);
    println!("mappings by outcome: {outcomes:?}");
    println!(
        "parse: candidates {}, in review {}, unmapped wordings {unmapped}",
        summary["candidates"], summary["in_review"]
    );
    println!("review reasons: {}", summary["reasons"]);
    println!("draft: {}", drafted["draft_summary"]);
    println!(
        "submit: reviewed {}, already {}, left out {:?}",
        submitted["reviewed"],
        submitted["already"],
        codes(&submitted["left_out"])
    );
    println!(
        "approve: reviewed {}, already {}, left out {:?}",
        approved["reviewed"],
        approved["already"],
        codes(&approved["left_out"])
    );
    for (step, took) in &timings {
        println!("time {step}: {} ms", took.as_millis());
    }
    println!("time total: {} ms", started.elapsed().as_millis());
}
