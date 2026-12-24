//! Workspace, branch scope and organization isolation (increment 1 gate).

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

fn codes(branches: &Value, key: &str) -> Vec<String> {
    branches
        .as_array()
        .expect("array")
        .iter()
        .map(|b| {
            let b = if key.is_empty() { b } else { &b[key] };
            b["code"].as_str().expect("code").to_owned()
        })
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn me_shows_roles_permissions_and_only_granted_branches(pool: PgPool) {
    let w = World::new(pool).await;
    let agent = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;

    let (status, me) = Call::get("/api/v1/me")
        .token(&agent.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["organization"]["code"], "MEDINA");
    assert_eq!(me["roles"], json!(["telesales_agent"]));
    assert_eq!(me["all_branches"], false);
    assert_eq!(codes(&me["branches"], "branch"), vec!["BR-A"]);
    let perms: Vec<&str> = me["branches"][0]["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert!(perms.contains(&"sales.order.confirm"));
    assert!(perms.contains(&"inventory.stock.read"));
    assert!(
        !perms.contains(&"pricing.override"),
        "agents cannot override prices"
    );
    assert_eq!(
        me["organization_permissions"],
        json!(["catalogue.read", "finance.collections"]),
        "agents follow up what customers owe"
    );
    assert!(me["working_branch_id"].is_null());

    let (status, branches) = Call::get("/api/v1/me/branches")
        .token(&agent.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(codes(&branches, "branch"), vec!["BR-A"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn all_branch_scope_includes_every_active_branch_main_first(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let (_, me) = Call::get("/api/v1/me")
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(me["all_branches"], true);
    assert_eq!(
        codes(&me["branches"], "branch"),
        vec!["MAIN", "BR-A", "BR-B"]
    );
    // The administrator has no stock or sales permissions anywhere: only setting up a site's
    // bins and printing its labels (warehouse plan section 13), which move no stock.
    for b in me["branches"].as_array().unwrap() {
        assert_eq!(
            b["permissions"],
            json!(["warehouse.bins.manage", "warehouse.labels.print"]),
            "admin is not a bypass role"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn working_branch_is_validated_server_side(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let agent = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let select = |branch: String| {
        Call::put("/api/v1/me/working-branch")
            .token(&agent.token)
            .json(json!({"branch_id": branch}))
    };

    let (status, me) = select(w.br_a.id.to_string()).send(&w.app).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["working_branch_id"], w.br_a.id.to_string());

    // Same organization, not granted.
    let (status, body) = select(w.br_b.id.to_string()).send(&w.app).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // Another organization's branch and an unknown ID are indistinguishable.
    let (status, _) = select(w.other_branch.id.to_string()).send(&w.app).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = select(uuid::Uuid::new_v4().to_string()).send(&w.app).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Deactivating the branch makes it unselectable and clears it from the workspace.
    let (status, body) = Call::patch(format!("/api/v1/branches/{}", w.br_a.id))
        .token(&admin.token)
        .json(json!({"expected_version": w.br_a.version, "active": false}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, me) = Call::get("/api/v1/me")
        .token(&agent.token)
        .send(&w.app)
        .await;
    assert!(me["working_branch_id"].is_null());
    assert_eq!(me["branches"], json!([]));
    let (status, body) = select(w.br_a.id.to_string()).send(&w.app).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "INVALID_STATE");
}

#[sqlx::test(migrations = "../../migrations")]
async fn removing_a_grant_removes_the_working_branch(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let agent = w
        .user(
            "agent@example.test",
            &["telesales_agent"],
            &[w.br_a.id, w.br_b.id],
        )
        .await;
    let agent_id = agent.user_id(&w.app).await;
    Call::put("/api/v1/me/working-branch")
        .token(&agent.token)
        .json(json!({"branch_id": w.br_b.id}))
        .send(&w.app)
        .await;

    let (_, member) = Call::get(format!("/api/v1/users/{agent_id}"))
        .token(&admin.token)
        .send(&w.app)
        .await;
    let (status, body) = Call::put(format!("/api/v1/users/{agent_id}/access"))
        .token(&admin.token)
        .json(json!({"expected_version": member["version"], "roles": ["telesales_agent"], "branch_ids": [w.br_a.id]}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (_, me) = Call::get("/api/v1/me")
        .token(&agent.token)
        .send(&w.app)
        .await;
    assert!(
        me["working_branch_id"].is_null(),
        "revoked branch must not stay selected"
    );
    assert_eq!(codes(&me["branches"], "branch"), vec!["BR-A"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn branch_reads_are_limited_to_scope(pool: PgPool) {
    let w = World::new(pool).await;
    let agent = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;

    let (_, list) = Call::get("/api/v1/branches")
        .token(&agent.token)
        .send(&w.app)
        .await;
    assert_eq!(codes(&list, ""), vec!["BR-A"]);
    assert_eq!(
        Call::get(format!("/api/v1/branches/{}", w.br_a.id))
            .token(&agent.token)
            .send(&w.app)
            .await
            .0,
        StatusCode::OK
    );
    // Guessing IDs: other branch in the same org, and a branch in another org.
    for id in [w.br_b.id, w.other_branch.id] {
        for path in [
            format!("/api/v1/branches/{id}"),
            format!("/api/v1/branches/{id}/locations"),
        ] {
            let (status, body) = Call::get(&path).token(&agent.token).send(&w.app).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn administrators_cannot_reach_another_organization(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let outsider = w
        .user_in(&w.other_org, "outsider@example.test", &["auditor"], &[])
        .await;
    let outsider_id = outsider.user_id(&w.app).await;
    let other = w.other_branch.id;

    let checks = vec![
        Call::get(format!("/api/v1/branches/{other}")),
        Call::patch(format!("/api/v1/branches/{other}"))
            .json(json!({"expected_version": 1, "name": "hijack"})),
        Call::get(format!("/api/v1/branches/{other}/locations")),
        Call::post(format!("/api/v1/branches/{other}/locations"))
            .idempotency("loc-x")
            .json(json!({"code": "X.1", "name": "x", "location_type": "store"})),
        Call::get(format!("/api/v1/users/{outsider_id}")),
        Call::put(format!("/api/v1/users/{outsider_id}/access"))
            .json(json!({"expected_version": 1, "roles": ["system_admin"], "all_branches": true})),
        Call::post(format!("/api/v1/users/{outsider_id}/suspend"))
            .idempotency("s-x")
            .json(json!({"expected_version": 1})),
        Call::post(format!("/api/v1/users/{outsider_id}/revoke-sessions"))
            .idempotency("r-x")
            .json(json!({})),
    ];
    for call in checks {
        let (status, body) = call.token(&admin.token).send(&w.app).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }

    // Lists never include the other organization's records.
    let (_, users) = Call::get("/api/v1/users")
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert!(!users.to_string().contains("outsider@example.test"));
    let (_, branches) = Call::get("/api/v1/branches")
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert!(!codes(&branches, "").contains(&"O-MAIN".to_owned()));

    // And the outsider still has their access untouched.
    assert_eq!(
        Call::get("/api/v1/me")
            .token(&outsider.token)
            .send(&w.app)
            .await
            .0,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn invitations_cannot_grant_another_organizations_branch(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@example.test").await;
    let (status, body) = Call::post("/api/v1/users")
        .token(&admin.token)
        .idempotency("inv-cross")
        .json(json!({
            "email": "x@example.test", "display_name": "X",
            "roles": ["telesales_agent"], "branch_ids": [w.other_branch.id]
        }))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "branch_ids");
}

#[sqlx::test(migrations = "../../migrations")]
async fn database_rejects_cross_organization_grants(pool: PgPool) {
    // Defence in depth: even bypassing the application, the composite key refuses it.
    let w = World::new(pool.clone()).await;
    let user = w
        .user("agent@example.test", &["telesales_agent"], &[])
        .await;
    let id = user.user_id(&w.app).await;
    let membership: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM memberships WHERE user_id = $1")
            .bind(id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    let res = sqlx::query(
        "INSERT INTO branch_grants (organization_id, membership_id, branch_id) VALUES ($1, $2, $3)",
    )
    .bind(w.org.id.as_uuid())
    .bind(membership)
    .bind(w.other_branch.id.as_uuid())
    .execute(&pool)
    .await;
    assert!(
        res.is_err(),
        "cross-organization grant must violate a foreign key"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn permissions_gate_admin_endpoints(pool: PgPool) {
    let w = World::new(pool).await;
    let agent = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let auditor = w.user("auditor@example.test", &["auditor"], &[]).await;

    let denied = vec![
        Call::get("/api/v1/users"),
        Call::get("/api/v1/roles"),
        Call::get("/api/v1/audit-events"),
        Call::post("/api/v1/branches")
            .idempotency("b1")
            .json(json!({"code": "BR-X", "name": "X", "kind": "branch"})),
        Call::post("/api/v1/users")
            .idempotency("u1")
            .json(json!({"email": "n@example.test", "display_name": "N", "roles": ["system_admin"], "all_branches": true})),
    ];
    for call in denied {
        let (status, body) = call.token(&agent.token).send(&w.app).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], "FORBIDDEN");
    }

    // Auditor can read users and audit, but cannot change anything.
    assert_eq!(
        Call::get("/api/v1/users")
            .token(&auditor.token)
            .send(&w.app)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        Call::get("/api/v1/audit-events")
            .token(&auditor.token)
            .send(&w.app)
            .await
            .0,
        StatusCode::OK
    );
    let (status, _) = Call::post("/api/v1/branches")
        .token(&auditor.token)
        .idempotency("b2")
        .json(json!({"code": "BR-Y", "name": "Y", "kind": "branch"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
