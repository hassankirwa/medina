//! Database guards for packaging (migration `catalogue_packaging`, ADR 0010).
//!
//! Like `catalogue_schema.rs`, these write SQL directly, bypassing the application, to prove
//! the rules hold for any writer: the organization's unit list, discrete base units, whole
//! conversions, one version in use, barcode checks and keys, alias owners, and four-eyes review.

use medina_domain::catalogue::packaging::{AliasOwner, AliasSource, Symbology, barcode_key};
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

    async fn scalar(&self, sql: &str) -> String {
        sqlx::query_scalar(AssertSqlSafe(sql.to_owned()))
            .fetch_one(&self.pool)
            .await
            .expect("test query")
    }

    /// Runs `sql` with `{id}`, `{org}` and `{maker}` filled in, returning the new row's id.
    async fn insert(&self, sql: &str) -> Result<Uuid, sqlx::Error> {
        let id = Uuid::now_v7();
        let sql = sql
            .replace("{id}", &id.to_string())
            .replace("{org}", &self.org.to_string())
            .replace("{maker}", &self.maker.to_string());
        self.exec(&sql).await.map(|()| id)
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

    async fn deactivate(&self, table: &str, id: Uuid) -> Result<(), sqlx::Error> {
        self.exec(&format!(
            "UPDATE {table} SET status = 'inactive' WHERE id = '{id}'"
        ))
        .await
    }

    async fn named(&self, table: &str, name: &str) -> Uuid {
        self.insert(&format!(
            "INSERT INTO {table} (id, organization_id, name, normalized_name, created_by, updated_by)
             VALUES ('{{id}}', '{{org}}', '{name}', lower('{name}'), '{{maker}}', '{{maker}}')"
        ))
        .await
        .expect("test setup query")
    }

    /// An approved synthetic medicine product (KB §17: fixtures are marked synthetic). Names
    /// carry a fresh id, so a test can make several.
    async fn approved_product(&self) -> Uuid {
        let tag = Uuid::now_v7().simple();
        let ingredient = self
            .named("ingredients", &format!("Synthetic Ingredient {tag}"))
            .await;
        self.approve("ingredients", ingredient)
            .await
            .expect("test setup query");
        let formulation = self
            .insert(
                "INSERT INTO formulations (id, organization_id, dosage_form, route, release_type,
                     display_label, identity_key, created_by, updated_by)
                 VALUES ('{id}', '{org}', 'capsule', 'oral', 'immediate',
                     'Synthetic Amoxicillin 500 mg capsule', 'key-{id}', '{maker}', '{maker}')",
            )
            .await
            .expect("test setup query");
        self.exec(&format!(
            "INSERT INTO formulation_ingredients (organization_id, formulation_id, ingredient_id, amount, unit)
             VALUES ('{}', '{formulation}', '{ingredient}', 500, 'mg')",
            self.org
        ))
        .await
        .expect("test setup query");
        self.approve("formulations", formulation)
            .await
            .expect("test setup query");
        let manufacturer = self
            .named("manufacturers", &format!("Synthetic Pharma {tag}"))
            .await;
        self.approve("manufacturers", manufacturer)
            .await
            .expect("test setup query");
        let product = self
            .insert(&format!(
                "INSERT INTO products (id, organization_id, product_kind, formulation_id,
                     manufacturer_id, display_label, identity_key, created_by, updated_by)
                 VALUES ('{{id}}', '{{org}}', 'medicine', '{formulation}', '{manufacturer}',
                     'Synthetic Amoxicillin 500 mg capsule', 'key-{{id}}', '{{maker}}', '{{maker}}')"
            ))
            .await
            .expect("test setup query");
        self.approve("products", product)
            .await
            .expect("test setup query");
        product
    }

    async fn sku(&self, product: Uuid, base_unit: &str) -> Result<Uuid, sqlx::Error> {
        self.insert(&format!(
            "INSERT INTO skus (id, organization_id, product_id, base_unit, presentation,
                 display_label, identity_key, created_by, updated_by)
             VALUES ('{{id}}', '{{org}}', '{product}', '{base_unit}', 'Box of 100',
                 'Synthetic SKU', 'key-{{id}}', '{{maker}}', '{{maker}}')"
        ))
        .await
    }

    /// An approved SKU counted in capsules.
    async fn approved_sku(&self) -> Uuid {
        let product = self.approved_product().await;
        let sku = self
            .sku(product, "capsule")
            .await
            .expect("test setup query");
        self.approve("skus", sku).await.expect("test setup query");
        sku
    }

    /// A draft unit of `sku`: one `unit` is `numerator / denominator` base units.
    async fn uom(
        &self,
        sku: Uuid,
        unit: &str,
        numerator: i32,
        denominator: i32,
        version: i32,
    ) -> Result<Uuid, sqlx::Error> {
        self.insert(&format!(
            "INSERT INTO sku_uoms (id, organization_id, sku_id, unit_code, conversion_version,
                 numerator, denominator, can_sell, can_purchase, created_by, updated_by)
             VALUES ('{{id}}', '{{org}}', '{sku}', '{unit}', {version}, {numerator}, {denominator},
                 true, true, '{{maker}}', '{{maker}}')"
        ))
        .await
    }

    async fn barcode(
        &self,
        sku: Uuid,
        unit: &str,
        code: &str,
        symbology: &str,
    ) -> Result<Uuid, sqlx::Error> {
        self.insert(&format!(
            "INSERT INTO barcodes (id, organization_id, sku_id, unit_code, barcode, symbology,
                 created_by, updated_by)
             VALUES ('{{id}}', '{{org}}', '{sku}', '{unit}', '{code}', '{symbology}',
                 '{{maker}}', '{{maker}}')"
        ))
        .await
    }

    /// `owners` is SQL for the four owner columns, e.g. `'<uuid>', NULL, NULL, NULL`.
    async fn alias(
        &self,
        owner_type: &str,
        owners: &str,
        alias: &str,
    ) -> Result<Uuid, sqlx::Error> {
        self.insert(&format!(
            "INSERT INTO aliases (id, organization_id, owner_type, ingredient_id, brand_id,
                 product_id, sku_id, alias, normalized_alias, source, created_by, updated_by)
             VALUES ('{{id}}', '{{org}}', '{owner_type}', {owners}, '{alias}', lower('{alias}'),
                 'staff', '{{maker}}', '{{maker}}')"
        ))
        .await
    }
}

/// The statement must fail on a database guard, not on a typo: SQLSTATE class 23 (integrity
/// constraint or `check_violation` raised by a trigger).
#[track_caller]
fn assert_refused<T: std::fmt::Debug>(result: Result<T, sqlx::Error>, why: &str) {
    match result {
        Ok(value) => panic!("database must refuse: {why} (got {value:?})"),
        Err(sqlx::Error::Database(e)) => {
            let code = e.code().unwrap_or_default();
            assert!(
                code.starts_with("23"),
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
            "barcode_symbology",
            texts(Symbology::ALL, Symbology::as_str),
        ),
        ("alias_owner", texts(AliasOwner::ALL, AliasOwner::as_str)),
        ("alias_source", texts(AliasSource::ALL, AliasSource::as_str)),
    ];
    for (type_name, domain) in pairs {
        assert_eq!(enum_values(&pool, type_name).await, domain, "{type_name}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_organization_gets_the_unit_list(pool: PgPool) {
    let db = Db::new(pool).await;
    let units = |org: Uuid| {
        format!(
            "SELECT string_agg(code, ',' ORDER BY code) FROM inventory_units WHERE organization_id = '{org}'"
        )
    };
    let seeded = "ampoule,bottle,box,capsule,carton,pack,pessary,piece,sachet,strip,suppository,tablet,tube,vial";
    assert_eq!(db.scalar(&units(db.org)).await, seeded);
    assert_eq!(db.scalar(&units(db.other_org)).await, seeded);
    // Every seeded unit is discrete; no pack sizes or factors are seeded.
    assert_eq!(
        db.scalar("SELECT bool_and(discrete)::text FROM inventory_units")
            .await,
        "true"
    );

    // Only the name may change: code and kind are what history relies on.
    db.exec(&format!(
        "UPDATE inventory_units SET name = 'Hard capsule' WHERE organization_id = '{}' AND code = 'capsule'",
        db.org
    ))
    .await
    .unwrap();
    assert_refused(
        db.exec(&format!(
            "UPDATE inventory_units SET code = 'cap' WHERE organization_id = '{}' AND code = 'capsule'",
            db.org
        ))
        .await,
        "renaming a unit code",
    );
    assert_refused(
        db.exec(&format!(
            "UPDATE inventory_units SET discrete = false WHERE organization_id = '{}' AND code = 'bottle'",
            db.org
        ))
        .await,
        "making a unit measured",
    );
    assert_refused(
        db.exec(&format!(
            "INSERT INTO inventory_units (organization_id, code, name, discrete)
             VALUES ('{}', 'CAP', 'Capsule', true)",
            db.org
        ))
        .await,
        "an upper-case code",
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_base_unit_is_listed_and_discrete(pool: PgPool) {
    let db = Db::new(pool).await;
    let product = db.approved_product().await;
    assert_refused(db.sku(product, "spoonful").await, "an unlisted base unit");
    db.exec(&format!(
        "INSERT INTO inventory_units (organization_id, code, name, discrete)
         VALUES ('{}', 'millilitre', 'Millilitre', false),
                ('{}', 'blister', 'Blister', true)",
        db.org, db.other_org
    ))
    .await
    .unwrap();
    assert_refused(db.sku(product, "millilitre").await, "a measured base unit");
    assert_refused(
        db.sku(product, "blister").await,
        "another organization's unit",
    );
    let sku = db.sku(product, "tablet").await.unwrap();
    assert_refused(
        db.exec(&format!(
            "UPDATE skus SET base_unit = 'millilitre' WHERE id = '{sku}'"
        ))
        .await,
        "editing a draft's base unit to a measured one",
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn units_hold_whole_base_units_and_the_base_unit_is_one(pool: PgPool) {
    let db = Db::new(pool).await;
    let sku = db.approved_sku().await;
    // Checked before the base row exists, so no other guard (one pending version) answers.
    assert_refused(
        db.uom(sku, "capsule", 10, 1, 1).await,
        "a base unit worth ten base units",
    );
    // KB §17 fixtures (synthetic): pack of 100 capsules, carton of 2,000.
    db.uom(sku, "capsule", 1, 1, 1).await.unwrap();
    db.uom(sku, "pack", 100, 1, 1).await.unwrap();
    db.uom(sku, "carton", 2_000, 1, 1).await.unwrap();
    assert_refused(db.uom(sku, "box", 1, 2, 1).await, "half a capsule per box");
    assert_refused(db.uom(sku, "box", 0, 1, 1).await, "a zero factor");
    assert_refused(db.uom(sku, "box", -5, 1, 1).await, "a negative factor");
    assert_refused(db.uom(sku, "spoonful", 5, 1, 1).await, "an unlisted unit");
}

#[sqlx::test(migrations = "../../migrations")]
async fn one_version_in_use_and_one_being_prepared(pool: PgPool) {
    let db = Db::new(pool).await;
    let sku = db.approved_sku().await;
    let v1 = db.uom(sku, "pack", 100, 1, 1).await.unwrap();
    assert_refused(
        db.uom(sku, "pack", 50, 1, 2).await,
        "a second draft of one unit",
    );
    db.approve("sku_uoms", v1).await.unwrap();
    assert_refused(
        db.uom(sku, "pack", 50, 1, 1).await,
        "a reused version number",
    );
    let v2 = db.uom(sku, "pack", 50, 1, 2).await.unwrap();
    db.submit("sku_uoms", v2).await.unwrap();
    assert_refused(
        db.approve_as("sku_uoms", v2, db.checker).await,
        "two versions in use",
    );
    // Approving a new version retires the old one; the old one stays readable.
    db.deactivate("sku_uoms", v1).await.unwrap();
    db.approve_as("sku_uoms", v2, db.checker).await.unwrap();
    assert_eq!(
        db.scalar(&format!(
            "SELECT string_agg(conversion_version || ':' || numerator || ':' || status, ',' ORDER BY conversion_version)
             FROM sku_uoms WHERE sku_id = '{sku}'"
        ))
        .await,
        "1:100:inactive,2:50:approved"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn packaging_records_follow_the_review_rules(pool: PgPool) {
    let db = Db::new(pool).await;
    let product = db.approved_product().await;
    let draft_sku = db.sku(product, "capsule").await.unwrap();
    let early = db.uom(draft_sku, "pack", 100, 1, 1).await.unwrap();
    assert_refused(
        db.approve("sku_uoms", early).await,
        "a unit of an unapproved SKU",
    );

    let sku = db.approved_sku().await;
    let pack = db.uom(sku, "pack", 100, 1, 1).await.unwrap();
    // A draft can change freely.
    db.exec(&format!(
        "UPDATE sku_uoms SET numerator = 200, description = 'pack of 200' WHERE id = '{pack}'"
    ))
    .await
    .unwrap();
    db.submit("sku_uoms", pack).await.unwrap();
    for change in [
        "numerator = 100",
        "can_sell = false",
        "order_multiple = 2",
        "description = 'pack of 100'",
    ] {
        assert_refused(
            db.exec(&format!("UPDATE sku_uoms SET {change} WHERE id = '{pack}'"))
                .await,
            change,
        );
    }
    assert_refused(
        db.approve_as("sku_uoms", pack, db.maker).await,
        "self-approval",
    );
    db.approve_as("sku_uoms", pack, db.checker).await.unwrap();
    assert_refused(
        db.exec(&format!(
            "UPDATE sku_uoms SET status = 'draft' WHERE id = '{pack}'"
        ))
        .await,
        "moving an approved unit back to draft",
    );
    assert_refused(
        db.insert(&format!(
            "INSERT INTO barcodes (id, organization_id, sku_id, unit_code, barcode, symbology,
                 status, created_by, updated_by, submitted_by, submitted_at, approved_by, approved_at)
             VALUES ('{{id}}', '{{org}}', '{sku}', 'pack', '00123', 'internal', 'approved',
                 '{{maker}}', '{{maker}}', '{{maker}}', now(), '{}', now())",
            db.checker
        ))
        .await,
        "a barcode written straight as approved",
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn barcodes_are_checked_and_keyed_like_the_domain(pool: PgPool) {
    let db = Db::new(pool).await;
    let sku = db.approved_sku().await;
    assert_refused(
        db.barcode(sku, "pack", "4006381333932", "gtin13").await,
        "a wrong check digit",
    );
    assert_refused(
        db.barcode(sku, "pack", "036000291452", "gtin13").await,
        "a GTIN-12 entered as GTIN-13",
    );
    assert_refused(
        db.barcode(sku, "pack", "has space", "internal").await,
        "a space in an internal code",
    );
    assert_refused(
        db.barcode(sku, "pack", &"9".repeat(49), "internal").await,
        "an internal code over 48 characters",
    );
    for (code, symbology) in [
        ("4006381333931", "gtin13"),
        ("036000291452", "gtin12"),
        ("96385074", "gtin8"),
        ("00012345600012", "gtin14"),
        ("00123", "internal"),
        ("12345678", "internal"),
        ("12345670", "internal"),
        ("0036000291452", "internal"),
    ] {
        let id = db.barcode(sku, "pack", code, symbology).await.unwrap();
        let (stored, key): (String, String) =
            sqlx::query_as("SELECT barcode, lookup_key FROM barcodes WHERE id = $1")
                .bind(id)
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(stored, code, "leading zeros are kept");
        assert_eq!(key, barcode_key(code), "{code}: SQL and Rust keys agree");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_active_barcode_finds_one_sku_and_is_reusable_once_retired(pool: PgPool) {
    let db = Db::new(pool).await;
    let first = db.approved_sku().await;
    let second = {
        let product = db.approved_product().await;
        let sku = db.sku(product, "capsule").await.unwrap();
        db.approve("skus", sku).await.unwrap();
        sku
    };
    for sku in [first, second] {
        let pack = db.uom(sku, "pack", 100, 1, 1).await.unwrap();
        db.approve("sku_uoms", pack).await.unwrap();
    }
    let carton = db
        .barcode(first, "carton", "00123", "internal")
        .await
        .unwrap();
    assert_refused(
        db.approve("barcodes", carton).await,
        "a barcode on a unit the SKU does not have",
    );

    // The same pack read as UPC-A and as EAN-13: one key.
    let upc = db
        .barcode(first, "pack", "036000291452", "gtin12")
        .await
        .unwrap();
    db.approve("barcodes", upc).await.unwrap();
    let ean = db
        .barcode(second, "pack", "0036000291452", "gtin13")
        .await
        .unwrap();
    db.submit("barcodes", ean).await.unwrap();
    assert_refused(
        db.approve_as("barcodes", ean, db.checker).await,
        "one code active on two SKUs",
    );
    // A recycled GTIN is accepted once the old barcode is retired (ADR 0010 §4).
    db.deactivate("barcodes", upc).await.unwrap();
    db.approve_as("barcodes", ean, db.checker).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_alias_has_one_approved_owner(pool: PgPool) {
    let db = Db::new(pool).await;
    let ingredient = db.named("ingredients", "Synthetic Paracetamol").await;
    let brand = db.named("brands", "Synthetic Panadol").await;
    let one = |id: Uuid| format!("'{id}', NULL, NULL, NULL");
    let brand_owner = format!("NULL, '{brand}', NULL, NULL");

    assert_refused(
        db.alias("ingredient", "NULL, NULL, NULL, NULL", "Acetaminophen")
            .await,
        "no owner",
    );
    assert_refused(
        db.alias(
            "ingredient",
            &format!("'{ingredient}', '{brand}', NULL, NULL"),
            "Acetaminophen",
        )
        .await,
        "two owners",
    );
    assert_refused(
        db.alias("brand", &one(ingredient), "Acetaminophen").await,
        "an owner type that does not match the owner",
    );
    let alias = db
        .alias("ingredient", &one(ingredient), "Acetaminophen")
        .await
        .unwrap();
    assert_refused(
        db.alias("ingredient", &one(ingredient), "ACETAMINOPHEN")
            .await,
        "the same alias twice on one owner",
    );
    // An alias may repeat across owners; search shows the ambiguity (ADR 0010).
    db.alias("brand", &brand_owner, "Acetaminophen")
        .await
        .unwrap();

    assert_refused(
        db.approve("aliases", alias).await,
        "an alias of an unapproved ingredient",
    );
    db.approve("ingredients", ingredient).await.unwrap();
    db.approve_as("aliases", alias, db.checker).await.unwrap();
    assert_eq!(
        db.scalar(&format!(
            "SELECT owner_id::text FROM aliases WHERE id = '{alias}'"
        ))
        .await,
        ingredient.to_string()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn references_stay_inside_one_organization(pool: PgPool) {
    let db = Db::new(pool).await;
    let sku = db.approved_sku().await;
    let foreign = |table: &str, columns: &str, values: &str| {
        format!(
            "INSERT INTO {table} (id, organization_id, {columns}, created_by, updated_by)
             VALUES ('{}', '{}', {values}, '{}', '{}')",
            Uuid::now_v7(),
            db.other_org,
            db.maker,
            db.maker
        )
    };
    assert_refused(
        db.exec(&foreign(
            "sku_uoms",
            "sku_id, unit_code, conversion_version, numerator, denominator, can_sell, can_purchase",
            &format!("'{sku}', 'pack', 1, 100, 1, true, true"),
        ))
        .await,
        "a unit of another organization's SKU",
    );
    assert_refused(
        db.exec(&foreign(
            "barcodes",
            "sku_id, unit_code, barcode, symbology",
            &format!("'{sku}', 'pack', '00123', 'internal'"),
        ))
        .await,
        "a barcode on another organization's SKU",
    );
    assert_refused(
        db.exec(&foreign(
            "aliases",
            "owner_type, sku_id, alias, normalized_alias, source",
            &format!("'sku', '{sku}', 'Amoxil', 'amoxil', 'staff'"),
        ))
        .await,
        "an alias of another organization's SKU",
    );
}

// 2b.2 review: an approved barcode always has an approved unit version to convert with.
#[sqlx::test(migrations = "../../migrations")]
async fn a_barcoded_unit_keeps_an_approved_version(pool: PgPool) {
    let db = Db::new(pool).await;
    let sku = db.approved_sku().await;
    let v1 = db.uom(sku, "pack", 100, 1, 1).await.unwrap();
    db.approve("sku_uoms", v1).await.unwrap();
    let code = db
        .barcode(sku, "pack", "036000291452", "gtin12")
        .await
        .unwrap();
    db.approve("barcodes", code).await.unwrap();
    assert_refused(
        db.deactivate("sku_uoms", v1).await,
        "retiring the only version of a barcoded unit",
    );

    // Replacing the version in one transaction is fine: the check runs at commit.
    let v2 = db.uom(sku, "pack", 50, 1, 2).await.unwrap();
    db.submit("sku_uoms", v2).await.unwrap();
    let mut tx = db.pool.begin().await.unwrap();
    for sql in [
        format!("UPDATE sku_uoms SET status = 'inactive' WHERE id = '{v1}'"),
        format!(
            "UPDATE sku_uoms SET status = 'approved', approved_by = '{}', approved_at = now()
             WHERE id = '{v2}'",
            db.checker
        ),
    ] {
        sqlx::query(AssertSqlSafe(sql))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();

    // Once the barcode is retired, the unit may be retired too.
    db.deactivate("barcodes", code).await.unwrap();
    db.deactivate("sku_uoms", v2).await.unwrap();
}

// Without the lock, the deactivation commits before the barcode and checks nothing.
#[sqlx::test(migrations = "../../migrations")]
async fn a_unit_retired_while_a_barcode_is_approved_waits_and_is_refused(pool: PgPool) {
    let db = Db::new(pool).await;
    let sku = db.approved_sku().await;
    let pack = db.uom(sku, "pack", 100, 1, 1).await.unwrap();
    db.approve("sku_uoms", pack).await.unwrap();
    let code = db
        .barcode(sku, "pack", "036000291452", "gtin12")
        .await
        .unwrap();
    db.submit("barcodes", code).await.unwrap();

    let mut approving = db.pool.begin().await.unwrap();
    sqlx::query(AssertSqlSafe(format!(
        "UPDATE barcodes SET status = 'approved', approved_by = '{}', approved_at = now()
         WHERE id = '{code}'",
        db.checker
    )))
    .execute(&mut *approving)
    .await
    .unwrap();

    let pool = db.pool.clone();
    let retiring = tokio::spawn(async move {
        let mut tx = pool.begin().await?;
        sqlx::query(AssertSqlSafe(format!(
            "UPDATE sku_uoms SET status = 'inactive' WHERE id = '{pack}'"
        )))
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    });
    // Give the deactivation time to reach the lock (or, without it, to commit).
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    approving.commit().await.unwrap();

    assert_refused(
        retiring.await.unwrap(),
        "retiring a unit while its barcode is being approved",
    );
    assert_eq!(
        db.scalar(&format!(
            "SELECT b.status || '/' || u.status FROM barcodes b JOIN sku_uoms u ON u.id = '{pack}'
             WHERE b.id = '{code}'"
        ))
        .await,
        "approved/approved"
    );
}

// The approval guard covers every kind of alias owner, not only ingredients.
#[sqlx::test(migrations = "../../migrations")]
async fn every_alias_owner_must_be_approved_first(pool: PgPool) {
    let db = Db::new(pool).await;
    let brand = db.named("brands", "Synthetic Brand").await;
    let manufacturer = db.named("manufacturers", "Synthetic Maker").await;
    let product = db
        .insert(&format!(
            "INSERT INTO products (id, organization_id, product_kind, manufacturer_id, name,
                 display_label, identity_key, created_by, updated_by)
             VALUES ('{{id}}', '{{org}}', 'other', '{manufacturer}', 'Synthetic Gloves',
                 'Synthetic Gloves', 'key-{{id}}', '{{maker}}', '{{maker}}')"
        ))
        .await
        .unwrap();
    let sku = db.sku(db.approved_product().await, "piece").await.unwrap();
    for (owner_type, owners, table, id) in [
        (
            "brand",
            format!("NULL, '{brand}', NULL, NULL"),
            "brands",
            brand,
        ),
        (
            "product",
            format!("NULL, NULL, '{product}', NULL"),
            "products",
            product,
        ),
        ("sku", format!("NULL, NULL, NULL, '{sku}'"), "skus", sku),
    ] {
        let alias = db
            .alias(owner_type, &owners, "Synthetic Nickname")
            .await
            .unwrap();
        assert_refused(
            db.approve("aliases", alias).await,
            &format!("an alias of a draft {owner_type}"),
        );
        if table == "products" {
            db.approve("manufacturers", manufacturer).await.unwrap();
        }
        db.approve(table, id).await.unwrap();
        db.approve_as("aliases", alias, db.checker).await.unwrap();
    }
}
