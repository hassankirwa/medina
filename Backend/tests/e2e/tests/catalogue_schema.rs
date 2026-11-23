//! Database guards for the catalogue (migration `catalogue_core`, ADR 0009).
//!
//! These write SQL directly, bypassing the application, to prove the rules hold for any
//! writer: four-eyes approval, frozen approved identity, approved parents, product shape,
//! exact amounts, organization boundaries and append-only review history.

use medina_domain::catalogue::classification::{DosageForm, ProductKind, ReleaseType, Route};
use medina_domain::catalogue::lifecycle::{
    CatalogueEntity, CatalogueStatus, DuplicateResolution, ReviewAction,
};
use medina_domain::catalogue::strength::MeasurementUnit;
use medina_e2e::World;
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

/// Two organizations and two users: a maker (drafts and submits) and a checker (approves).
struct Db {
    pool: PgPool,
    org: Uuid,
    other_org: Uuid,
    maker: Uuid,
    checker: Uuid,
}

impl Db {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let mut users = vec![];
        for email in ["maker@example.test", "checker@example.test"] {
            let id = Uuid::now_v7();
            sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $2)")
                .bind(id)
                .bind(email)
                .execute(&pool)
                .await
                .expect("test setup query");
            users.push(id);
        }
        Self {
            pool,
            org: w.org.id.as_uuid(),
            other_org: w.other_org.id.as_uuid(),
            maker: users[0],
            checker: users[1],
        }
    }

    async fn exec(&self, sql: &str) -> Result<(), sqlx::Error> {
        // Test-only SQL built from fixed fragments and generated UUIDs, never user input.
        sqlx::query(AssertSqlSafe(sql.to_owned()))
            .execute(&self.pool)
            .await
            .map(|_| ())
    }

    /// Inserts a draft named record (ingredient or manufacturer) in `org`.
    async fn named(&self, table: &str, org: Uuid, name: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO {table} (id, organization_id, name, normalized_name, created_by, updated_by)
             VALUES ($1, $2, $3, lower($3), $4, $4)"
        )))
        .bind(id)
        .bind(org)
        .bind(name)
        .bind(self.maker)
        .execute(&self.pool)
        .await
        .expect("test setup query");
        id
    }

    async fn formulation(&self, ingredient: Option<Uuid>) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO formulations (id, organization_id, dosage_form, route, release_type,
                 display_label, identity_key, created_by, updated_by)
             VALUES ($1, $2, 'tablet', 'oral', 'immediate', 'Test 500 mg tablet', $3, $4, $4)",
        )
        .bind(id)
        .bind(self.org)
        .bind(format!("key-{id}"))
        .bind(self.maker)
        .execute(&self.pool)
        .await
        .expect("test setup query");
        if let Some(ingredient) = ingredient {
            self.strength(id, ingredient, "500", "NULL")
                .await
                .expect("test setup query");
        }
        id
    }

    async fn strength(
        &self,
        formulation: Uuid,
        ingredient: Uuid,
        amount: &str,
        per: &str,
    ) -> Result<(), sqlx::Error> {
        let (per_amount, per_unit) = match per {
            "NULL" => ("NULL".to_owned(), "NULL".to_owned()),
            other => {
                let (a, u) = other.split_once(' ').expect("per is \"<amount> <unit>\"");
                (format!("'{a}'"), format!("'{u}'"))
            }
        };
        self.exec(&format!(
            "INSERT INTO formulation_ingredients
                 (organization_id, formulation_id, ingredient_id, amount, unit, per_amount, per_unit)
             VALUES ('{}', '{formulation}', '{ingredient}', '{amount}', 'mg', {per_amount}, {per_unit})",
            self.org
        ))
        .await
    }

    async fn medicine(&self, formulation: Uuid, manufacturer: Uuid) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO products (id, organization_id, product_kind, formulation_id, manufacturer_id,
                 display_label, identity_key, created_by, updated_by)
             VALUES ($1, $2, 'medicine', $3, $4, 'Test product', $5, $6, $6)",
        )
        .bind(id)
        .bind(self.org)
        .bind(formulation)
        .bind(manufacturer)
        .bind(format!("key-{id}"))
        .bind(self.maker)
        .execute(&self.pool)
        .await
        .expect("test setup query");
        id
    }

    async fn sku(&self, product: Uuid) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO skus (id, organization_id, product_id, base_unit, presentation,
                 display_label, identity_key, created_by, updated_by)
             VALUES ($1, $2, $3, 'tablet', 'Blister of 10', 'Test SKU', $4, $5, $5)",
        )
        .bind(id)
        .bind(self.org)
        .bind(product)
        .bind(format!("key-{id}"))
        .bind(self.maker)
        .execute(&self.pool)
        .await
        .expect("test setup query");
        id
    }

    async fn submit(&self, table: &str, id: Uuid) -> Result<(), sqlx::Error> {
        self.exec(&format!(
            "UPDATE {table} SET status = 'in_review', submitted_by = '{}', submitted_at = now()
             WHERE id = '{id}'",
            self.maker
        ))
        .await
    }

    async fn approve_as(&self, table: &str, id: Uuid, approver: Uuid) -> Result<(), sqlx::Error> {
        self.exec(&format!(
            "UPDATE {table} SET status = 'approved', approved_by = '{approver}', approved_at = now()
             WHERE id = '{id}'"
        ))
        .await
    }

    /// Submit as the maker and approve as the checker.
    async fn approve(&self, table: &str, id: Uuid) -> Result<(), sqlx::Error> {
        self.submit(table, id).await?;
        self.approve_as(table, id, self.checker).await
    }
}

/// The statement must fail on a database guard, not on a typo: SQLSTATE class 23 (integrity
/// constraint or `check_violation` raised by a trigger) or 42501 (append-only trigger).
fn assert_refused(result: Result<(), sqlx::Error>, why: &str) {
    match result {
        Ok(()) => panic!("database must refuse: {why}"),
        Err(sqlx::Error::Database(e)) => {
            let code = e.code().unwrap_or_default();
            assert!(
                code.starts_with("23") || code == "42501",
                "{why}: refused for the wrong reason ({code}): {e}"
            );
        }
        Err(other) => panic!("{why}: unexpected error {other}"),
    }
}

async fn enum_values(pool: &PgPool, type_name: &str) -> Vec<String> {
    sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT unnest(enum_range(NULL::{type_name}))::text"
    )))
    .fetch_all(pool)
    .await
    .expect("test setup query")
}

fn texts<T: Copy>(all: &[T], as_str: fn(T) -> &'static str) -> Vec<String> {
    all.iter().map(|v| as_str(*v).to_owned()).collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn database_vocabularies_match_the_domain(pool: PgPool) {
    let pairs = [
        (
            "catalogue_status",
            texts(CatalogueStatus::ALL, CatalogueStatus::as_str),
        ),
        (
            "review_action",
            texts(ReviewAction::ALL, ReviewAction::as_str),
        ),
        ("dosage_form", texts(DosageForm::ALL, DosageForm::as_str)),
        ("administration_route", texts(Route::ALL, Route::as_str)),
        ("release_type", texts(ReleaseType::ALL, ReleaseType::as_str)),
        ("product_kind", texts(ProductKind::ALL, ProductKind::as_str)),
        (
            "measurement_unit",
            texts(MeasurementUnit::ALL, MeasurementUnit::as_str),
        ),
        (
            "catalogue_entity",
            texts(CatalogueEntity::ALL, CatalogueEntity::as_str),
        ),
        (
            "duplicate_resolution",
            texts(DuplicateResolution::ALL, DuplicateResolution::as_str),
        ),
    ];
    for (type_name, domain) in pairs {
        assert_eq!(enum_values(&pool, type_name).await, domain, "{type_name}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn approver_cannot_be_the_submitter(pool: PgPool) {
    let db = Db::new(pool).await;
    let id = db.named("ingredients", db.org, "Amoxicillin").await;
    db.submit("ingredients", id).await.unwrap();
    assert_refused(
        db.approve_as("ingredients", id, db.maker).await,
        "self-approval",
    );
    db.approve_as("ingredients", id, db.checker).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn review_columns_agree_with_status(pool: PgPool) {
    let db = Db::new(pool).await;
    let id = db.named("manufacturers", db.org, "Synthetic Pharma").await;
    assert_refused(
        db.exec(&format!(
            "UPDATE manufacturers SET status = 'in_review' WHERE id = '{id}'"
        ))
        .await,
        "in review without a submitter",
    );
    db.submit("manufacturers", id).await.unwrap();
    assert_refused(
        db.exec(&format!(
            "UPDATE manufacturers SET status = 'approved' WHERE id = '{id}'"
        ))
        .await,
        "approved without an approver",
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn approved_identity_is_frozen(pool: PgPool) {
    let db = Db::new(pool).await;
    let ingredient = db.named("ingredients", db.org, "Paracetamol").await;
    // Drafts can change identity freely.
    db.exec(&format!(
        "UPDATE ingredients SET name = 'Paracetamol BP', normalized_name = 'paracetamol bp' WHERE id = '{ingredient}'"
    ))
    .await
    .unwrap();
    db.approve("ingredients", ingredient).await.unwrap();
    assert_refused(
        db.exec(&format!(
            "UPDATE ingredients SET normalized_name = 'acetaminophen' WHERE id = '{ingredient}'"
        ))
        .await,
        "renaming an approved ingredient",
    );

    let formulation = db.formulation(Some(ingredient)).await;
    db.approve("formulations", formulation).await.unwrap();
    assert_refused(
        db.exec(&format!(
            "UPDATE formulations SET route = 'sublingual' WHERE id = '{formulation}'"
        ))
        .await,
        "changing an approved formulation's route",
    );
    let other = db.named("ingredients", db.org, "Caffeine").await;
    assert_refused(
        db.strength(formulation, other, "65", "NULL").await,
        "adding an ingredient to an approved formulation",
    );
    assert_refused(
        db.exec(&format!(
            "UPDATE formulation_ingredients SET amount = 650 WHERE formulation_id = '{formulation}'"
        ))
        .await,
        "changing an approved strength",
    );
    assert_refused(
        db.exec(&format!(
            "DELETE FROM formulation_ingredients WHERE formulation_id = '{formulation}'"
        ))
        .await,
        "removing an approved ingredient row",
    );
    // Descriptive fields stay editable.
    db.exec(&format!(
        "UPDATE formulations SET display_label = 'Paracetamol BP 500 mg tablet' WHERE id = '{formulation}'"
    ))
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn approval_needs_approved_parents(pool: PgPool) {
    let db = Db::new(pool).await;
    let ingredient = db.named("ingredients", db.org, "Ibuprofen").await;
    let manufacturer = db.named("manufacturers", db.org, "Synthetic Labs").await;

    let empty = db.formulation(None).await;
    assert_refused(
        db.approve("formulations", empty).await,
        "formulation without ingredients",
    );

    let formulation = db.formulation(Some(ingredient)).await;
    assert_refused(
        db.approve("formulations", formulation).await,
        "formulation with a draft ingredient",
    );
    db.approve("ingredients", ingredient).await.unwrap();
    db.approve_as("formulations", formulation, db.checker)
        .await
        .unwrap();

    let product = db.medicine(formulation, manufacturer).await;
    assert_refused(
        db.approve("products", product).await,
        "product with a draft manufacturer",
    );
    db.approve("manufacturers", manufacturer).await.unwrap();
    db.approve_as("products", product, db.checker)
        .await
        .unwrap();

    let draft_product = db.medicine(formulation, manufacturer).await;
    let sku = db.sku(draft_product).await;
    assert_refused(db.approve("skus", sku).await, "SKU with a draft product");

    // Inserting a row already approved cannot skip the check.
    assert_refused(
        db.exec(&format!(
            "INSERT INTO skus (id, organization_id, product_id, base_unit, presentation, display_label,
                 identity_key, status, created_by, updated_by, submitted_by, submitted_at,
                 approved_by, approved_at)
             VALUES ('{}', '{}', '{draft_product}', 'tablet', 'Box', 'X', 'k', 'approved',
                 '{m}', '{m}', '{m}', now(), '{c}', now())",
            Uuid::now_v7(),
            db.org,
            m = db.maker,
            c = db.checker
        ))
        .await,
        "SKU inserted as approved under a draft product",
    );

    let good_sku = db.sku(product).await;
    db.approve("skus", good_sku).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_shape_matches_its_kind(pool: PgPool) {
    let db = Db::new(pool).await;
    let manufacturer = db.named("manufacturers", db.org, "Synthetic Devices").await;
    let formulation = db.formulation(None).await;
    let insert = |kind: &str, formulation: &str, attrs: &str| {
        // A medicine is named by its formulation; other kinds carry their own name.
        let name = if kind == "medicine" { "NULL" } else { "'X'" };
        format!(
            "INSERT INTO products (id, organization_id, product_kind, formulation_id, manufacturer_id,
                 device_attributes, name, display_label, identity_key, created_by, updated_by)
             VALUES ('{}', '{}', '{kind}', {formulation}, '{manufacturer}', {attrs}, {name}, 'X', 'k', '{m}', '{m}')",
            Uuid::now_v7(),
            db.org,
            m = db.maker
        )
    };
    let f = format!("'{formulation}'");
    let attrs = "'{\"sterile\": true}'";
    assert_refused(
        db.exec(&insert("medicine", "NULL", "NULL")).await,
        "medicine without formulation",
    );
    assert_refused(
        db.exec(&insert("device", "NULL", "NULL")).await,
        "device without attributes",
    );
    assert_refused(
        db.exec(&insert("device", &f, attrs)).await,
        "device with ingredients",
    );
    assert_refused(
        db.exec(&insert("medicine", &f, attrs)).await,
        "medicine with device attributes",
    );
    assert_refused(
        db.exec(&insert("device", "NULL", "'[1]'")).await,
        "attributes not an object",
    );
    db.exec(&insert("device", "NULL", attrs)).await.unwrap();
    db.exec(&insert("other", "NULL", "NULL")).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn amounts_are_exact_and_never_rounded(pool: PgPool) {
    let db = Db::new(pool).await;
    let formulation = db.formulation(None).await;
    // Each attempt uses a fresh ingredient so the primary key never hides the real reason.
    let cases = [
        ("0", "NULL", false),
        ("-1", "NULL", false),
        ("0.0000001", "NULL", false),
        ("1000000000000", "NULL", false),
        ("250", "5 iu", false),
        ("500.000", "NULL", true),
        ("250", "5 ml", true),
        ("0.000001", "NULL", true),
    ];
    for (i, (amount, per, ok)) in cases.into_iter().enumerate() {
        let ingredient = db
            .named("ingredients", db.org, &format!("Ingredient {i}"))
            .await;
        let result = db.strength(formulation, ingredient, amount, per).await;
        assert_eq!(result.is_ok(), ok, "{amount} per {per}: {result:?}");
    }

    let stored: String =
        sqlx::query_scalar("SELECT amount::text FROM formulation_ingredients WHERE amount < 0.001")
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(stored, "0.000001");

    let percent = db.named("ingredients", db.org, "Hydrocortisone").await;
    assert_refused(
        db.exec(&format!(
            "INSERT INTO formulation_ingredients
                 (organization_id, formulation_id, ingredient_id, amount, unit, per_amount, per_unit)
             VALUES ('{}', '{formulation}', '{percent}', 1, 'percent', 5, 'ml')",
            db.org
        ))
        .await,
        "a percentage with a denominator",
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn references_stay_inside_one_organization(pool: PgPool) {
    let db = Db::new(pool).await;
    let foreign_manufacturer = db
        .named("manufacturers", db.other_org, "Other Org Pharma")
        .await;
    let foreign_ingredient = db
        .named("ingredients", db.other_org, "Other Org Ingredient")
        .await;
    let formulation = db.formulation(None).await;
    assert_refused(
        db.strength(formulation, foreign_ingredient, "1", "NULL")
            .await,
        "another organization's ingredient",
    );
    assert_refused(
        db.exec(&format!(
            "INSERT INTO products (id, organization_id, product_kind, formulation_id, manufacturer_id,
                 display_label, identity_key, created_by, updated_by)
             VALUES ('{}', '{}', 'medicine', '{formulation}', '{foreign_manufacturer}', 'X', 'k', '{m}', '{m}')",
            Uuid::now_v7(),
            db.org,
            m = db.maker
        ))
        .await,
        "another organization's manufacturer",
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn names_and_stock_codes_are_unique_where_lookup_needs_it(pool: PgPool) {
    let db = Db::new(pool).await;
    db.named("ingredients", db.org, "Metformin").await;
    let dup = db
        .exec(&format!(
            "INSERT INTO ingredients (id, organization_id, name, normalized_name, created_by, updated_by)
             VALUES ('{}', '{}', 'METFORMIN', 'metformin', '{m}', '{m}')",
            Uuid::now_v7(),
            db.org,
            m = db.maker
        ))
        .await;
    assert_refused(dup, "the same ingredient twice");
    // Another organization may use the same name.
    db.named("ingredients", db.other_org, "Metformin").await;

    // A brand name repeats only under different manufacturers (or none, once).
    let brand = |manufacturer: &str| {
        format!(
            "INSERT INTO brands (id, organization_id, name, normalized_name, manufacturer_id, created_by, updated_by)
             VALUES ('{}', '{}', 'Synthbrand', 'synthbrand', {manufacturer}, '{m}', '{m}')",
            Uuid::now_v7(),
            db.org,
            m = db.maker
        )
    };
    let (m1, m2) = (
        db.named("manufacturers", db.org, "Maker One").await,
        db.named("manufacturers", db.org, "Maker Two").await,
    );
    db.exec(&brand("NULL")).await.unwrap();
    assert_refused(
        db.exec(&brand("NULL")).await,
        "same brand, no manufacturer, twice",
    );
    db.exec(&brand(&format!("'{m1}'"))).await.unwrap();
    db.exec(&brand(&format!("'{m2}'"))).await.unwrap();
    assert_refused(
        db.exec(&brand(&format!("'{m1}'"))).await,
        "same brand and manufacturer twice",
    );

    // Stock codes are generated, distinct, and cannot be repeated by hand.
    let formulation = db.formulation(None).await;
    let product = db.medicine(formulation, m1).await;
    let (a, b) = (db.sku(product).await, db.sku(product).await);
    let codes: Vec<i64> =
        sqlx::query_scalar("SELECT stock_code FROM skus WHERE id = ANY($1) ORDER BY stock_code")
            .bind(vec![a, b])
            .fetch_all(&db.pool)
            .await
            .unwrap();
    assert_eq!(codes.len(), 2);
    assert_ne!(codes[0], codes[1]);
    assert_refused(
        db.exec(&format!(
            "UPDATE skus SET stock_code = {} WHERE id = '{b}'",
            codes[0]
        ))
        .await,
        "reusing a stock code",
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn review_history_is_append_only_and_reasons_are_kept(pool: PgPool) {
    let db = Db::new(pool).await;
    let id = db.named("ingredients", db.org, "Cetirizine").await;
    let review = |action: &str, comment: &str| {
        format!(
            "INSERT INTO catalogue_reviews (id, organization_id, entity, entity_id, action, from_status,
                 to_status, actor_user_id, comment)
             VALUES ('{}', '{}', 'ingredient', '{id}', '{action}', 'in_review', 'draft', '{}', {comment})",
            Uuid::now_v7(),
            db.org,
            db.checker
        )
    };
    assert_refused(
        db.exec(&review("reject", "NULL")).await,
        "reject without a reason",
    );
    db.exec(&review("reject", "'wrong salt form'"))
        .await
        .unwrap();
    for sql in [
        "UPDATE catalogue_reviews SET comment = 'changed'",
        "DELETE FROM catalogue_reviews",
        "TRUNCATE catalogue_reviews",
    ] {
        assert_refused(db.exec(sql).await, sql);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn duplicate_flags_are_consistent(pool: PgPool) {
    let db = Db::new(pool).await;
    let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
    let flag = |entity: Uuid, candidate: Uuid, tail: &str| {
        format!(
            "INSERT INTO catalogue_duplicate_flags (id, organization_id, entity, entity_id, candidate_id,
                 reason{}) VALUES ('{}', '{}', 'sku', '{entity}', '{candidate}', 'same_identity_key'{})",
            if tail.is_empty() { "" } else { ", resolution, resolved_by" },
            Uuid::now_v7(),
            db.org,
            tail
        )
    };
    assert_refused(
        db.exec(&flag(a, a, "")).await,
        "a record flagged against itself",
    );
    assert_refused(
        db.exec(&flag(a, b, &format!(", 'open', '{}'", db.checker)))
            .await,
        "an open flag with a resolver",
    );
    db.exec(&flag(a, b, "")).await.unwrap();
    assert_refused(db.exec(&flag(a, b, "")).await, "the same flag twice");
}

#[sqlx::test(migrations = "../../migrations")]
async fn status_moves_only_along_the_lifecycle(pool: PgPool) {
    let db = Db::new(pool).await;
    let id = db.named("ingredients", db.org, "Loratadine").await;
    let set =
        |status: &str| format!("UPDATE ingredients SET status = '{status}' WHERE id = '{id}'");

    // Draft cannot jump straight to approved, even with the review columns filled in.
    assert_refused(
        db.exec(&format!(
            "UPDATE ingredients SET status = 'approved', submitted_by = '{m}', submitted_at = now(),
                 approved_by = '{c}', approved_at = now() WHERE id = '{id}'",
            m = db.maker,
            c = db.checker
        ))
        .await,
        "draft straight to approved",
    );
    db.approve("ingredients", id).await.unwrap();

    // Moving an approved record back to draft would unfreeze its identity.
    assert_refused(db.exec(&set("draft")).await, "approved back to draft");
    assert_refused(
        db.exec(&set("in_review")).await,
        "approved back to in_review",
    );
    db.exec(&set("inactive")).await.unwrap();
    assert_refused(db.exec(&set("approved")).await, "inactive back to approved");
    assert_refused(db.exec(&set("draft")).await, "inactive back to draft");

    // Every record starts as a draft.
    assert_refused(
        db.exec(&format!(
            "INSERT INTO ingredients (id, organization_id, name, normalized_name, status, created_by,
                 updated_by, submitted_by, submitted_at)
             VALUES ('{}', '{}', 'Desloratadine', 'desloratadine', 'in_review', '{m}', '{m}', '{m}', now())",
            Uuid::now_v7(),
            db.org,
            m = db.maker
        ))
        .await,
        "inserted already in review",
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn review_rows_describe_real_transitions(pool: PgPool) {
    let db = Db::new(pool).await;
    let id = db.named("ingredients", db.org, "Omeprazole").await;
    let review = |action: &str, from: &str, to: &str| {
        format!(
            "INSERT INTO catalogue_reviews (id, organization_id, entity, entity_id, action, from_status,
                 to_status, actor_user_id, comment)
             VALUES ('{}', '{}', 'ingredient', '{id}', '{action}', '{from}', '{to}', '{}', 'reason')",
            Uuid::now_v7(),
            db.org,
            db.checker
        )
    };
    assert_refused(
        db.exec(&review("approve", "draft", "approved")).await,
        "approval recorded from draft",
    );
    assert_refused(
        db.exec(&review("submit", "draft", "approved")).await,
        "submit recorded as approving",
    );
    for (action, from, to) in [
        ("submit", "draft", "in_review"),
        ("reject", "in_review", "draft"),
        ("submit", "draft", "in_review"),
        ("approve", "in_review", "approved"),
        ("deactivate", "approved", "inactive"),
    ] {
        db.exec(&review(action, from, to)).await.unwrap();
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn ingredient_row_waits_for_a_concurrent_submit(pool: PgPool) {
    let db = Db::new(pool.clone()).await;
    let first = db.named("ingredients", db.org, "Amlodipine").await;
    let second = db.named("ingredients", db.org, "Valsartan").await;
    let formulation = db.formulation(Some(first)).await;

    // Transaction 1 submits the formulation and holds its row lock.
    let mut submit = pool.begin().await.unwrap();
    sqlx::query(
        "UPDATE formulations SET status = 'in_review', submitted_by = $2, submitted_at = now()
         WHERE id = $1",
    )
    .bind(formulation)
    .bind(db.maker)
    .execute(&mut *submit)
    .await
    .unwrap();

    // Transaction 2 adds an ingredient row while the submit is uncommitted.
    let insert = {
        let (pool, org) = (pool.clone(), db.org);
        tokio::spawn(async move {
            sqlx::query(
                "INSERT INTO formulation_ingredients (organization_id, formulation_id, ingredient_id, amount, unit)
                 VALUES ($1, $2, $3, 160, 'mg')",
            )
            .bind(org)
            .bind(formulation)
            .bind(second)
            .execute(&pool)
            .await
            .map(|_| ())
        })
    };

    // Commit only once transaction 2 is provably blocked on the formulation row.
    let mut waited = false;
    for _ in 0..200 {
        let blocked: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'
               AND query LIKE 'INSERT INTO formulation_ingredients%'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        if blocked > 0 {
            waited = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        waited,
        "the ingredient insert must wait for the submit's row lock"
    );
    submit.commit().await.unwrap();

    assert_refused(
        insert.await.unwrap(),
        "ingredient added to a formulation that was submitted meanwhile",
    );
}

/// The constraint a refused statement names.
fn refused_by(result: Result<(), sqlx::Error>) -> String {
    match result {
        Ok(()) => panic!("database must refuse"),
        Err(e) => e
            .as_database_error()
            .and_then(|d| d.constraint().map(str::to_owned))
            .unwrap_or_else(|| panic!("refused without a constraint name: {e}")),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unverified_product_keeps_its_source_and_any_brand_owner(pool: PgPool) {
    let db = Db::new(pool).await;
    let owner = db
        .named("manufacturers", db.org, "Synthetic Owner Ltd")
        .await;
    let brand = |manufacturer: String| {
        let id = Uuid::now_v7();
        let sql = format!(
            "INSERT INTO brands (id, organization_id, name, normalized_name, manufacturer_id, created_by, updated_by)
             VALUES ('{id}', '{}', 'B{id}', 'b{id}', {manufacturer}, '{m}', '{m}')",
            db.org,
            m = db.maker
        );
        (id, sql)
    };
    let (owned, sql) = brand(format!("'{owner}'"));
    db.exec(&sql).await.unwrap();
    let (free, sql) = brand("NULL".into());
    db.exec(&sql).await.unwrap();
    // An "other" product: no formulation needed. No manufacturer in every case.
    let product = |brand: Option<Uuid>, label: &str| {
        let brand = brand.map_or("NULL".into(), |b| format!("'{b}'"));
        format!(
            "INSERT INTO products (id, organization_id, product_kind, manufacturer_id, brand_id,
                 name, original_label, display_label, identity_key, created_by, updated_by)
             VALUES ('{}', '{}', 'other', NULL, {brand}, 'Gloves', {label}, 'X', 'k', '{m}', '{m}')",
            Uuid::now_v7(),
            db.org,
            m = db.maker
        )
    };

    assert_eq!(
        refused_by(db.exec(&product(None, "NULL")).await),
        "products_unverified_keeps_source"
    );
    db.exec(&product(None, "'GLOVES STERILE 7.5'"))
        .await
        .unwrap();
    // A brand with a known owner settles the manufacturer.
    assert_eq!(
        refused_by(db.exec(&product(Some(owned), "'GLOVES 7.5'")).await),
        "products_brand_manufacturer"
    );
    db.exec(&product(Some(free), "'GLOVES 8'")).await.unwrap();
    // Nor may the brand gain an owner under an unverified product.
    assert_eq!(
        refused_by(
            db.exec(&format!(
                "UPDATE brands SET manufacturer_id = '{owner}' WHERE id = '{free}'"
            ))
            .await
        ),
        "products_brand_manufacturer"
    );
}
