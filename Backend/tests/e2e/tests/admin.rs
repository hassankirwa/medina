//! Branch and user administration: idempotency, versions, safeguards and audit evidence.

use axum::http::StatusCode;
use medina_domain::identity::{Permission, PermissionScope};
use medina_e2e::*;
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrations = "../../migrations")]
async fn branch_lifecycle_with_validation(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let create = |key: &str, body: serde_json::Value| {
        Call::post("/api/v1/branches")
            .token(&admin.token)
            .idempotency(key)
            .json(body)
    };

    let (status, branch) = create(
        "c1",
        json!({"code": "br-c", "name": " Branch C ", "kind": "branch"}),
    )
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::CREATED, "{branch}");
    assert_eq!(branch["code"], "BR-C");
    assert_eq!(branch["name"], "Branch C");
    assert_eq!(branch["timezone"], "Africa/Nairobi");
    assert_eq!(branch["version"], 1);

    let (status, body) = create(
        "c2",
        json!({"code": "BR-C", "name": "Dup", "kind": "branch"}),
    )
    .send(&w.app)
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("DUPLICATE_CODE"))
    );
    let (status, body) = create(
        "c3",
        json!({"code": "MAIN2", "name": "M", "kind": "main_warehouse"}),
    )
    .send(&w.app)
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("MAIN_WAREHOUSE_EXISTS"))
    );
    let (status, _) = create(
        "c4",
        json!({"code": "BR-D", "name": "D", "kind": "branch", "timezone": "Mars/Olympus"}),
    )
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = create(
        "c5",
        json!({"code": "BAD CODE", "name": "D", "kind": "branch"}),
    )
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = create("c6", json!({"code": "BR-E", "name": "E", "kind": "depot"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Optimistic concurrency on edits.
    let id = branch["id"].as_str().unwrap();
    let edit = |version: i64, name: &str| {
        Call::patch(format!("/api/v1/branches/{id}"))
            .token(&admin.token)
            .json(json!({"expected_version": version, "name": name, "timezone": "Africa/Kampala"}))
    };
    let (status, updated) = edit(1, "Branch C renamed").send(&w.app).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(
        (updated["version"].as_i64(), updated["timezone"].as_str()),
        (Some(2), Some("Africa/Kampala"))
    );
    let (status, body) = edit(1, "stale").send(&w.app).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("VERSION_CONFLICT"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn locations_stay_inside_their_branch(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let create = |branch: String, key: &str, body: serde_json::Value| {
        Call::post(format!("/api/v1/branches/{branch}/locations"))
            .token(&admin.token)
            .idempotency(key)
            .json(body)
    };
    let (status, store) = create(
        w.main.id.to_string(),
        "l1",
        json!({"code": "main.wh", "name": "WH", "location_type": "warehouse"}),
    )
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::CREATED, "{store}");
    assert_eq!(store["code"], "MAIN.WH");
    let (status, bin) = create(
        w.main.id.to_string(),
        "l2",
        json!({"code": "MAIN.WH.A1", "name": "Bin A1", "location_type": "bin", "parent_location_id": store["id"]}),
    )
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::CREATED, "{bin}");

    // A parent in another branch is refused by the database's composite key.
    let (status, body) = create(
        w.br_a.id.to_string(),
        "l3",
        json!({"code": "BR-A.BIN", "name": "Bad", "location_type": "bin", "parent_location_id": store["id"]}),
    )
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (status, body) = create(
        w.br_a.id.to_string(),
        "l4",
        json!({"code": "MAIN.WH", "name": "Dup", "location_type": "store"}),
    )
    .send(&w.app)
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("DUPLICATE_CODE"))
    );

    let (_, list) = Call::get(format!("/api/v1/branches/{}/locations", w.main.id))
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(list.as_array().unwrap().len(), 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn idempotent_invite_replays_and_detects_key_reuse(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let admin = w.admin("admin@example.test").await;
    let body = json!({"email": "new@example.test", "display_name": "New Agent", "roles": ["telesales_agent"], "branch_ids": [w.br_a.id]});
    let invite = |key: &str, body: serde_json::Value| {
        Call::post("/api/v1/users")
            .token(&admin.token)
            .idempotency(key)
            .json(body)
    };

    let (s1, first) = invite("invite-1", body.clone()).send(&w.app).await;
    assert_eq!(s1, StatusCode::CREATED, "{first}");
    assert_eq!(first["user_status"], "invited");
    assert_eq!(first["linked"], false);

    // Retry after a lost response: same result, nothing done twice.
    let (s2, second) = invite("invite-1", body.clone()).send(&w.app).await;
    assert_eq!(s2, StatusCode::CREATED);
    assert_eq!(first, second);
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE action = 'identity.member.invited' AND object_id = $1")
        .bind(first["user_id"].as_str().unwrap().parse::<uuid::Uuid>().unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(audits, 1);

    // Same key, different request.
    let mut changed = body.clone();
    changed["roles"] = json!(["sales_supervisor"]);
    let (status, err) = invite("invite-1", changed).send(&w.app).await;
    assert_eq!(
        (status, err["code"].as_str()),
        (StatusCode::CONFLICT, Some("IDEMPOTENCY_CONFLICT"))
    );

    // New key, same person: a real duplicate.
    let (status, err) = invite("invite-2", body.clone()).send(&w.app).await;
    assert_eq!(
        (status, err["code"].as_str()),
        (StatusCode::CONFLICT, Some("ALREADY_MEMBER"))
    );

    // The key is required.
    let (status, err) = Call::post("/api/v1/users")
        .token(&admin.token)
        .json(body)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(err["details"]["fields"][0]["field"], "Idempotency-Key");
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_requests_with_one_key_create_one_branch(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let admin = w.admin("admin@example.test").await;
    admin.user_id(&w.app).await;
    let body = json!({"code": "BR-RACE", "name": "Race", "kind": "branch"});
    let calls = (0..8).map(|_| {
        let (app, token, body) = (w.app.clone(), admin.token.clone(), body.clone());
        async move {
            Call::post("/api/v1/branches")
                .token(&token)
                .idempotency("race-key")
                .json(body)
                .send(&app)
                .await
        }
    });
    let results = futures_join(calls).await;
    let ids: std::collections::HashSet<String> = results
        .iter()
        .map(|(status, b)| {
            assert_eq!(*status, StatusCode::CREATED, "{b}");
            b["id"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(ids.len(), 1, "every retry returns the same branch");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM branches WHERE code = 'BR-RACE'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

async fn futures_join<F: std::future::Future + Send + 'static>(
    futures: impl Iterator<Item = F>,
) -> Vec<F::Output>
where
    F::Output: Send + 'static,
{
    let handles: Vec<_> = futures.map(tokio::spawn).collect();
    let mut out = vec![];
    for h in handles {
        out.push(h.await.expect("task"));
    }
    out
}

#[sqlx::test(migrations = "../../migrations")]
async fn idempotency_keys_are_per_user(pool: PgPool) {
    let w = World::new(pool).await;
    let a = w.admin("a@example.test").await;
    let b = w.admin("b@example.test").await;
    let body = json!({"code": "BR-K", "name": "K", "kind": "branch"});
    let (s, _) = Call::post("/api/v1/branches")
        .token(&a.token)
        .idempotency("shared")
        .json(body.clone())
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, err) = Call::post("/api/v1/branches")
        .token(&b.token)
        .idempotency("shared")
        .json(body)
        .send(&w.app)
        .await;
    assert_eq!(
        (s, err["code"].as_str()),
        (StatusCode::CONFLICT, Some("IDEMPOTENCY_CONFLICT"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn access_changes_are_versioned_and_audited(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let auditor = w.user("auditor@example.test", &["auditor"], &[]).await;
    let agent = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let agent_id = agent.user_id(&w.app).await;
    let (_, member) = Call::get(format!("/api/v1/users/{agent_id}"))
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(member["linked"], true);
    let v = member["version"].as_i64().unwrap();

    let set = |version: i64, roles: serde_json::Value| {
        Call::put(format!("/api/v1/users/{agent_id}/access"))
            .token(&admin.token)
            .header("x-request-id", "req-access-1")
            .json(json!({"expected_version": version, "roles": roles, "branch_ids": [w.br_a.id, w.br_b.id]}))
    };
    let (status, updated) = set(v, json!(["sales_supervisor"])).send(&w.app).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["roles"], json!(["sales_supervisor"]));
    assert_eq!(updated["version"].as_i64(), Some(v + 1));
    let (status, _) = set(v, json!(["auditor"])).send(&w.app).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = set(v + 1, json!(["no_such_role"])).send(&w.app).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The agent's next request reflects the new access immediately.
    let (_, me) = Call::get("/api/v1/me")
        .token(&agent.token)
        .send(&w.app)
        .await;
    assert_eq!(me["roles"], json!(["sales_supervisor"]));
    assert_eq!(me["branches"].as_array().unwrap().len(), 2);

    // Audit evidence names the actor, session, request and before/after.
    let (status, events) = Call::get(format!(
        "/api/v1/audit-events?object_type=user&object_id={agent_id}"
    ))
    .token(&auditor.token)
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::OK);
    let event = events["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "identity.member.access_changed")
        .expect("access_changed event");
    let admin_id = admin.user_id(&w.app).await;
    assert_eq!(event["actor_type"], "user");
    assert_eq!(event["actor_user_id"], admin_id.to_string());
    assert_eq!(event["session_id"], format!("sid-{}", admin.subject));
    assert_eq!(event["request_id"], "req-access-1");
    assert_eq!(
        event["changes"]["before"]["roles"],
        json!(["telesales_agent"])
    );
    assert_eq!(
        event["changes"]["after"]["roles"],
        json!(["sales_supervisor"])
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn administrators_cannot_change_their_own_access(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let id = admin.user_id(&w.app).await;
    let (_, me) = Call::get(format!("/api/v1/users/{id}"))
        .token(&admin.token)
        .send(&w.app)
        .await;
    let (status, _) = Call::put(format!("/api/v1/users/{id}/access"))
        .token(&admin.token)
        .json(json!({"expected_version": me["version"], "roles": ["system_admin", "sales_supervisor"], "all_branches": true}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no self-escalation");
    let (status, _) = Call::post(format!("/api/v1/users/{id}/suspend"))
        .token(&admin.token)
        .idempotency("self-suspend")
        .json(json!({"expected_version": me["version"]}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no self-lockout");
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_admins_demoting_each_other_cannot_both_succeed(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let a = w.admin("a@example.test").await;
    let b = w.admin("b@example.test").await;
    let a_id = a.user_id(&w.app).await;
    let b_id = b.user_id(&w.app).await;
    let version = |id| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i32>("SELECT version FROM memberships WHERE user_id = $1")
                .bind(medina_domain::shared::ids::UserId::as_uuid(&id))
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let (va, vb) = (version(a_id).await, version(b_id).await);
    async fn demote(
        app: &axum::Router,
        token: &str,
        target: medina_domain::shared::ids::UserId,
        v: i32,
    ) -> (StatusCode, serde_json::Value) {
        Call::put(format!("/api/v1/users/{target}/access"))
            .token(token)
            .json(json!({"expected_version": v, "roles": ["auditor"], "all_branches": true}))
            .send(app)
            .await
    }
    let (ra, rb) = tokio::join!(
        demote(&w.app, &a.token, b_id, vb),
        demote(&w.app, &b.token, a_id, va)
    );
    let ok = [ra.0, rb.0]
        .iter()
        .filter(|s| **s == StatusCode::OK)
        .count();
    assert_eq!(ok, 1, "exactly one demotion wins: {ra:?} / {rb:?}");
    for (status, _) in [&ra, &rb] {
        assert!(matches!(
            *status,
            StatusCode::OK | StatusCode::CONFLICT | StatusCode::FORBIDDEN
        ));
    }
    let managers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM membership_roles WHERE role_code = 'system_admin'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(managers, 1, "the organization keeps one administrator");
}

#[sqlx::test(migrations = "../../migrations")]
async fn suspension_blocks_and_reactivation_restores(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let agent = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let id = agent.user_id(&w.app).await;
    let (_, m) = Call::get(format!("/api/v1/users/{id}"))
        .token(&admin.token)
        .send(&w.app)
        .await;

    let (status, suspended) = Call::post(format!("/api/v1/users/{id}/suspend"))
        .token(&admin.token)
        .idempotency("susp-1")
        .json(json!({"expected_version": m["version"], "reason": "left the company"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{suspended}");
    assert_eq!(suspended["membership_status"], "suspended");
    let (status, body) = Call::get("/api/v1/me")
        .token(&agent.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, _) = Call::post(format!("/api/v1/users/{id}/reactivate"))
        .token(&admin.token)
        .idempotency("react-1")
        .json(json!({"expected_version": suspended["version"]}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        Call::get("/api/v1/me")
            .token(&agent.token)
            .send(&w.app)
            .await
            .0,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn users_list_is_paginated(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    for i in 0..4 {
        w.user(&format!("u{i}@example.test"), &["auditor"], &[])
            .await;
    }
    let mut seen = vec![];
    let mut after: Option<String> = None;
    loop {
        let path = match &after {
            Some(c) => format!("/api/v1/users?limit=2&after={c}"),
            None => "/api/v1/users?limit=2".into(),
        };
        let (status, page) = Call::get(path).token(&admin.token).send(&w.app).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        for item in page["items"].as_array().unwrap() {
            seen.push(item["email"].as_str().unwrap().to_owned());
        }
        match page["next_cursor"].as_str() {
            Some(c) => after = Some(c.to_owned()),
            None => break,
        }
    }
    assert_eq!(seen.len(), 5);
    let (status, _) = Call::get("/api/v1/users?limit=500")
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "../../migrations")]
async fn roles_catalogue_lists_permissions(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let (status, roles) = Call::get("/api/v1/roles")
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK);
    let codes: Vec<&str> = roles
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["code"].as_str().unwrap())
        .collect();
    // Finance F3 added `balance_approver`.
    assert_eq!(codes.len(), 17);
    assert!(
        !codes.contains(&"accounts_user"),
        "replaced by finance_officer"
    );
    assert!(!codes.contains(&"catalogue_steward"), "removed by BD-46");
    for expected in [
        "system_admin",
        "super_admin",
        "telesales_agent",
        "sales_clerk",
        "procurement_officer",
        "finance_officer",
        "warehouse_operator",
        "receiving_clerk",
        "receiving_verifier",
        "branch_manager",
        "director",
        "auditor",
        "balance_approver",
    ] {
        assert!(codes.contains(&expected));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn permission_catalogue_matches_the_code(pool: PgPool) {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT code, scope::text FROM permissions ORDER BY code")
            .fetch_all(&pool)
            .await
            .unwrap();
    let mut db: Vec<(String, String)> = rows;
    let mut code: Vec<(String, String)> = Permission::ALL
        .iter()
        .map(|p| {
            let scope = match p.scope() {
                PermissionScope::Organization => "organization",
                PermissionScope::Branch => "branch",
            };
            (p.code().to_owned(), scope.to_owned())
        })
        .collect();
    db.sort();
    code.sort();
    assert_eq!(
        db, code,
        "migrations and medina_domain::identity::Permission disagree"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn system_admin_cannot_post_stock_or_price(pool: PgPool) {
    let perms: Vec<String> = sqlx::query_scalar(
        "SELECT permission_code FROM role_permissions WHERE role_code = 'system_admin'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    for p in perms {
        assert!(
            !(p.starts_with("inventory.") || p.starts_with("pricing.") || p.starts_with("sales.")),
            "administrator must not hold {p}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn super_admin_holds_every_permission_including_later_ones(pool: PgPool) {
    let missing = || {
        sqlx::query_scalar::<_, String>(
            "SELECT code FROM permissions p WHERE NOT EXISTS (
               SELECT 1 FROM role_permissions rp
                WHERE rp.role_code = 'super_admin' AND rp.permission_code = p.code)",
        )
        .fetch_all(&pool)
    };
    assert_eq!(missing().await.unwrap(), Vec::<String>::new());

    // A permission added by a later migration reaches the super admin too.
    sqlx::query("INSERT INTO permissions (code, scope, description) VALUES ('test.future', 'organization', 'x')")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(missing().await.unwrap(), Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn super_admin_holds_every_permission_at_its_branches(pool: PgPool) {
    let w = World::new(pool).await;
    let sa = w
        .user(
            "super@example.test",
            &["super_admin"],
            &[w.main.id, w.br_a.id, w.br_b.id],
        )
        .await;
    let (status, me) = Call::get("/api/v1/me").token(&sa.token).send(&w.app).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let org = me["organization_permissions"].to_string();
    for p in [
        "identity.user.manage",
        "procurement.po.approve",
        "catalogue.approve",
        "audit.read",
    ] {
        assert!(org.contains(p), "missing {p}");
    }
    let branches = me["branches"].as_array().unwrap();
    assert_eq!(branches.len(), 3, "every granted branch");
    for b in branches {
        let perms = b["permissions"].to_string();
        for p in [
            "inventory.receive.post",
            "inventory.quality.release",
            "sales.order.confirm",
        ] {
            assert!(perms.contains(p), "missing {p} at {}", b["code"]);
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn audit_events_are_append_only(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let _ = w.admin("admin@example.test").await;
    for sql in [
        "UPDATE audit_events SET action = 'x.y'",
        "DELETE FROM audit_events",
        "TRUNCATE audit_events",
    ] {
        let err = sqlx::query(sql).execute(&pool).await;
        assert!(err.is_err(), "{sql} must be rejected");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn recorders_never_hold_the_matching_approval(pool: PgPool) {
    // Maker-checker: a role that records or requests must not also approve the same thing.
    // Except super_admin (BD-40), which holds everything; the record-level four-eyes check
    // still stops a super admin approving their own work.
    let pairs = [
        ("inventory.receive.post", "inventory.quality.release"),
        ("procurement.po.draft", "procurement.po.approve"),
        ("planning.replenishment.run", "planning.suggestion.approve"),
        ("imports.approve", "imports.commit"),
    ];
    for (record, approve) in pairs {
        let overlap: Vec<String> = sqlx::query_scalar(
            "SELECT a.role_code FROM role_permissions a JOIN role_permissions b
               ON a.role_code = b.role_code
             WHERE a.permission_code = $1 AND b.permission_code = $2
               AND a.role_code <> 'super_admin'",
        )
        .bind(record)
        .bind(approve)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert!(
            overlap.is_empty(),
            "{overlap:?} hold both {record} and {approve}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn branch_manager_approvals_are_limited_to_their_branch(pool: PgPool) {
    let w = World::new(pool).await;
    let head = w
        .user("head.a@example.test", &["branch_manager"], &[w.br_a.id])
        .await;
    let (status, me) = Call::get("/api/v1/me")
        .token(&head.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let branches = me["branches"].as_array().unwrap();
    assert_eq!(branches.len(), 1, "a head of branch sees only their branch");
    let perms = branches[0]["permissions"].to_string();
    for p in [
        "inventory.count.approve",
        "transfers.approve",
        "pricing.override",
    ] {
        assert!(perms.contains(p), "missing {p}");
    }
    // No organization-wide approvals or user administration.
    let org = me["organization_permissions"].to_string();
    assert!(!org.contains("procurement.po.approve") && !org.contains("identity.user.manage"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn director_reads_everything_but_cannot_administer_users(pool: PgPool) {
    let w = World::new(pool).await;
    let director = w.user("director@example.test", &["director"], &[]).await;
    let (_, me) = Call::get("/api/v1/me")
        .token(&director.token)
        .send(&w.app)
        .await;
    let org = me["organization_permissions"].to_string();
    for p in [
        "procurement.po.approve",
        "planning.suggestion.approve",
        "imports.commit",
        "audit.read",
    ] {
        assert!(org.contains(p), "missing {p}");
    }
    assert_eq!(
        Call::get("/api/v1/users")
            .token(&director.token)
            .send(&w.app)
            .await
            .0,
        StatusCode::OK
    );
    let (status, _) = Call::post("/api/v1/users")
        .token(&director.token)
        .idempotency("d-1")
        .json(json!({"email": "x@example.test", "display_name": "X", "roles": ["director"], "all_branches": true}))
        .send(&w.app)
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "user administration stays with system_admin"
    );
}
