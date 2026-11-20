//! Catalogue records, review and duplicate flags (increment 2a, ADR 0009).
//!
//! Business rules live in `medina_application::catalogue`; this module supplies what needs
//! the database: row locks, parent names for labels, identity-key matches and the makers of
//! a record. Database triggers (20261118000001-3) back up every rule for other writers.

use std::collections::HashMap;
use std::str::FromStr;

use medina_application::catalogue::{decide_resolution, decide_review, ensure_draft};
use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::catalogue::{
    Brand, CatalogueDraft, CatalogueRecord, CatalogueStore, DuplicateFlag, FlagResolution,
    Formulation, FormulationIngredient, Ingredient, Manufacturer, NewBrand, NewFormulation,
    NewIngredient, NewManufacturer, NewProduct, NewSku, Product, RecordRef, RecordState,
    ReviewContext, ReviewRequest, Sku,
};
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::classification::{DosageForm, ReleaseType};
use medina_domain::catalogue::identity::{
    Contents, DeviceAttributes, ProductShape, formulation_label, product_key, product_label,
    sku_key, sku_label,
};
use medina_domain::catalogue::lifecycle::{
    CatalogueEntity, CatalogueStatus, DuplicateResolution, ReviewAction,
};
use medina_domain::catalogue::naming::{OriginalLabel, StockCode};
use medina_domain::catalogue::strength::{MeasurementUnit, Strength};
use medina_domain::shared::amount::PositiveAmount;
use medina_domain::shared::ids::{
    BrandId, DuplicateFlagId, FormulationId, IngredientId, ManufacturerId, OrganizationId,
    ProductId, SkuId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, FOREIGN_KEY_VIOLATION, UNIQUE_VIOLATION, audit_meta, check_version, claim,
    complete, constraint, db,
};

const CHECK_VIOLATION: &str = "23514";
/// Longest generated label (`display_label` CHECK).
const MAX_LABEL_CHARS: usize = 500;
/// Duplicate candidates recorded per write; more means the key is too coarse to help.
const MAX_FLAG_CANDIDATES: i64 = 50;

const STATE_COLUMNS: &str = "status::text AS status, version, created_by, created_at, updated_by, \
     updated_at, submitted_by, submitted_at, approved_by, approved_at";

fn table(entity: CatalogueEntity) -> &'static str {
    match entity {
        CatalogueEntity::Ingredient => "ingredients",
        CatalogueEntity::Manufacturer => "manufacturers",
        CatalogueEntity::Brand => "brands",
        CatalogueEntity::Formulation => "formulations",
        CatalogueEntity::Product => "products",
        CatalogueEntity::Sku => "skus",
    }
}

fn columns(entity: CatalogueEntity) -> &'static str {
    match entity {
        CatalogueEntity::Ingredient => "id, name",
        CatalogueEntity::Manufacturer => "id, name, country_code",
        CatalogueEntity::Brand => "id, name, manufacturer_id",
        CatalogueEntity::Formulation => {
            "id, dosage_form::text AS dosage_form, route::text AS route, \
             release_type::text AS release_type, display_label"
        }
        CatalogueEntity::Product => {
            "id, product_kind::text AS product_kind, formulation_id, manufacturer_id, brand_id, \
             device_attributes, name, original_label, display_label"
        }
        CatalogueEntity::Sku => {
            "id, product_id, stock_code, base_unit, presentation, \
             contents_amount::text AS contents_amount, contents_unit::text AS contents_unit, \
             display_label"
        }
    }
}

/// Only these tables have a generated label and an identity key.
fn has_identity_key(entity: CatalogueEntity) -> bool {
    matches!(
        entity,
        CatalogueEntity::Formulation | CatalogueEntity::Product | CatalogueEntity::Sku
    )
}

/// Catalogue history names a person: created_by, submitted_by and review rows are users.
fn user(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("catalogue changes need a signed-in user".into()))
}

/// Stored data that no longer parses is a bug or tampering, never a caller error.
fn corrupt(error: impl std::fmt::Display) -> AppError {
    AppError::internal(format!("stored catalogue data is invalid: {error}"))
}

fn label(field: &str, text: String) -> AppResult<String> {
    if text.chars().count() > MAX_LABEL_CHARS {
        return Err(AppError::field(
            field,
            format!("the generated label would be longer than {MAX_LABEL_CHARS} characters"),
        ));
    }
    Ok(text)
}

// ---------------------------------------------------------------------------
// Reading rows
// ---------------------------------------------------------------------------

fn state(row: &PgRow) -> AppResult<RecordState> {
    let status: String = row.try_get("status").map_err(db)?;
    let user_at = |col: &str| -> AppResult<Option<UserId>> {
        let id: Option<Uuid> = row.try_get(col).map_err(db)?;
        Ok(id.map(UserId::from_uuid))
    };
    Ok(RecordState {
        status: status.parse().map_err(corrupt)?,
        version: row.try_get("version").map_err(db)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        updated_by: UserId::from_uuid(row.try_get("updated_by").map_err(db)?),
        updated_at: row.try_get("updated_at").map_err(db)?,
        submitted_by: user_at("submitted_by")?,
        submitted_at: row.try_get("submitted_at").map_err(db)?,
        approved_by: user_at("approved_by")?,
        approved_at: row.try_get("approved_at").map_err(db)?,
    })
}

fn stored_amount(raw: &str) -> AppResult<PositiveAmount> {
    PositiveAmount::parse("amount", raw).map_err(corrupt)
}

fn stored_enum<T: FromStr>(row: &PgRow, col: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    let text: String = row.try_get(col).map_err(db)?;
    text.parse().map_err(corrupt)
}

/// One record row. Formulation ingredients are attached by [`attach_ingredients`].
fn record_row(entity: CatalogueEntity, row: &PgRow) -> AppResult<CatalogueRecord> {
    let id: Uuid = row.try_get("id").map_err(db)?;
    let state = state(row)?;
    Ok(match entity {
        CatalogueEntity::Ingredient => CatalogueRecord::Ingredient(Ingredient {
            id: IngredientId::from_uuid(id),
            name: row.try_get("name").map_err(db)?,
            state,
        }),
        CatalogueEntity::Manufacturer => CatalogueRecord::Manufacturer(Manufacturer {
            id: ManufacturerId::from_uuid(id),
            name: row.try_get("name").map_err(db)?,
            country_code: row.try_get("country_code").map_err(db)?,
            state,
        }),
        CatalogueEntity::Brand => {
            let manufacturer: Option<Uuid> = row.try_get("manufacturer_id").map_err(db)?;
            CatalogueRecord::Brand(Brand {
                id: BrandId::from_uuid(id),
                name: row.try_get("name").map_err(db)?,
                manufacturer_id: manufacturer.map(ManufacturerId::from_uuid),
                state,
            })
        }
        CatalogueEntity::Formulation => CatalogueRecord::Formulation(Formulation {
            id: FormulationId::from_uuid(id),
            ingredients: Vec::new(),
            dosage_form: stored_enum(row, "dosage_form")?,
            route: stored_enum(row, "route")?,
            release_type: stored_enum(row, "release_type")?,
            display_label: row.try_get("display_label").map_err(db)?,
            state,
        }),
        CatalogueEntity::Product => {
            let formulation: Option<Uuid> = row.try_get("formulation_id").map_err(db)?;
            let brand: Option<Uuid> = row.try_get("brand_id").map_err(db)?;
            let device: Option<serde_json::Value> = row.try_get("device_attributes").map_err(db)?;
            let original: Option<String> = row.try_get("original_label").map_err(db)?;
            CatalogueRecord::Product(Product {
                id: ProductId::from_uuid(id),
                kind: stored_enum(row, "product_kind")?,
                formulation_id: formulation.map(FormulationId::from_uuid),
                manufacturer_id: ManufacturerId::from_uuid(
                    row.try_get("manufacturer_id").map_err(db)?,
                ),
                brand_id: brand.map(BrandId::from_uuid),
                device_attributes: device
                    .map(serde_json::from_value::<DeviceAttributes>)
                    .transpose()
                    .map_err(corrupt)?,
                name: row.try_get("name").map_err(db)?,
                original_label: original
                    .as_deref()
                    .map(OriginalLabel::parse)
                    .transpose()
                    .map_err(corrupt)?,
                display_label: row.try_get("display_label").map_err(db)?,
                state,
            })
        }
        CatalogueEntity::Sku => {
            let stock_code: i64 = row.try_get("stock_code").map_err(db)?;
            let amount: Option<String> = row.try_get("contents_amount").map_err(db)?;
            let unit: Option<String> = row.try_get("contents_unit").map_err(db)?;
            let contents = match (amount, unit) {
                (Some(a), Some(u)) => Some(
                    Contents::new(
                        stored_amount(&a)?,
                        u.parse::<MeasurementUnit>().map_err(corrupt)?,
                    )
                    .map_err(corrupt)?,
                ),
                _ => None,
            };
            CatalogueRecord::Sku(Sku {
                id: SkuId::from_uuid(id),
                product_id: ProductId::from_uuid(row.try_get("product_id").map_err(db)?),
                stock_code: u64::try_from(stock_code)
                    .map_err(corrupt)
                    .and_then(|n| StockCode::from_sequence(n).map_err(corrupt))?,
                base_unit: row.try_get("base_unit").map_err(db)?,
                presentation: row.try_get("presentation").map_err(db)?,
                contents,
                display_label: row.try_get("display_label").map_err(db)?,
                state,
            })
        }
    })
}

/// Loads every formulation's ingredient rows, in entered order, with one query.
async fn attach_ingredients(
    conn: &mut PgConnection,
    records: &mut [CatalogueRecord],
) -> AppResult<()> {
    let ids: Vec<Uuid> = records
        .iter()
        .filter_map(|r| match r {
            CatalogueRecord::Formulation(f) => Some(f.id.as_uuid()),
            _ => None,
        })
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let rows = sqlx::query(
        "SELECT fi.formulation_id, fi.ingredient_id, i.name, fi.amount::text AS amount,
                fi.unit::text AS unit, fi.per_amount::text AS per_amount,
                fi.per_unit::text AS per_unit
         FROM formulation_ingredients fi
         JOIN ingredients i ON i.id = fi.ingredient_id
         WHERE fi.formulation_id = ANY($1)
         ORDER BY fi.formulation_id, fi.position",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut by_formulation: HashMap<Uuid, Vec<FormulationIngredient>> = HashMap::new();
    for row in &rows {
        let amount: String = row.try_get("amount").map_err(db)?;
        let unit: String = row.try_get("unit").map_err(db)?;
        let per_amount: Option<String> = row.try_get("per_amount").map_err(db)?;
        let per_unit: Option<String> = row.try_get("per_unit").map_err(db)?;
        let strength = Strength::new(
            stored_amount(&amount)?,
            unit.parse().map_err(corrupt)?,
            per_amount.as_deref().map(stored_amount).transpose()?,
            per_unit
                .as_deref()
                .map(MeasurementUnit::from_str)
                .transpose()
                .map_err(corrupt)?,
        )
        .map_err(corrupt)?;
        by_formulation
            .entry(row.try_get("formulation_id").map_err(db)?)
            .or_default()
            .push(FormulationIngredient {
                ingredient_id: IngredientId::from_uuid(row.try_get("ingredient_id").map_err(db)?),
                ingredient_name: row.try_get("name").map_err(db)?,
                strength,
            });
    }
    for record in records {
        if let CatalogueRecord::Formulation(f) = record {
            f.ingredients = by_formulation.remove(&f.id.as_uuid()).unwrap_or_default();
        }
    }
    Ok(())
}

/// One record; `lock` takes the row lock that every command on it holds to the end.
async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    target: RecordRef,
    lock: bool,
) -> AppResult<Option<CatalogueRecord>> {
    let entity = target.entity();
    let sql = format!(
        "SELECT {}, {STATE_COLUMNS} FROM {} WHERE organization_id = $1 AND id = $2{}",
        columns(entity),
        table(entity),
        if lock { " FOR UPDATE" } else { "" }
    );
    let Some(row) = sqlx::query(AssertSqlSafe(sql))
        .bind(org.as_uuid())
        .bind(target.uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
    else {
        return Ok(None);
    };
    let mut records = [record_row(entity, &row)?];
    attach_ingredients(conn, &mut records).await?;
    let [record] = records;
    Ok(Some(record))
}

async fn load_locked(
    conn: &mut PgConnection,
    org: OrganizationId,
    target: RecordRef,
) -> AppResult<CatalogueRecord> {
    load(conn, org, target, true)
        .await?
        .ok_or(AppError::NotFound(target.entity().as_str()))
}

// ---------------------------------------------------------------------------
// Labels and identity keys, from the draft plus parent names
// ---------------------------------------------------------------------------

async fn formulation_text(
    conn: &mut PgConnection,
    org: OrganizationId,
    ordered: &[(IngredientId, Strength)],
    form: DosageForm,
    release: ReleaseType,
) -> AppResult<String> {
    let ids: Vec<Uuid> = ordered.iter().map(|(id, _)| id.as_uuid()).collect();
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, name FROM ingredients WHERE organization_id = $1 AND id = ANY($2)",
    )
    .bind(org.as_uuid())
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let names: HashMap<Uuid, String> = rows.into_iter().collect();
    let mut parts = Vec::with_capacity(ordered.len());
    for (id, strength) in ordered {
        let name = names
            .get(&id.as_uuid())
            .ok_or(AppError::NotFound("ingredient"))?;
        parts.push((name.as_str(), strength));
    }
    label("ingredients", formulation_label(&parts, form, release))
}

/// Label of a product from its parts: the formulation's label for a medicine, the given
/// name otherwise, behind the brand name. Also checks the brand's manufacturer.
async fn product_text(
    conn: &mut PgConnection,
    org: OrganizationId,
    shape: &ProductShape,
    manufacturer: ManufacturerId,
    brand: Option<BrandId>,
    name: Option<&str>,
) -> AppResult<String> {
    let known: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM manufacturers WHERE organization_id = $1 AND id = $2")
            .bind(org.as_uuid())
            .bind(manufacturer.as_uuid())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?;
    known.ok_or(AppError::NotFound("manufacturer"))?;
    let generic = match (shape, name) {
        (ProductShape::Medicine { formulation }, _) => sqlx::query_scalar::<_, String>(
            "SELECT display_label FROM formulations WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(formulation.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("formulation"))?,
        (_, Some(name)) => name.to_owned(),
        (_, None) => return Err(corrupt("a device or other product without a name")),
    };
    let brand_name = match brand {
        None => None,
        Some(brand) => {
            let (brand_name, owner): (String, Option<Uuid>) = sqlx::query_as(
                "SELECT name, manufacturer_id FROM brands WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(brand.as_uuid())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?
            .ok_or(AppError::NotFound("brand"))?;
            if owner.is_some_and(|m| m != manufacturer.as_uuid()) {
                return Err(AppError::field(
                    "brand_id",
                    "the brand belongs to a different manufacturer",
                ));
            }
            Some(brand_name)
        }
    };
    label("name", product_label(&generic, brand_name.as_deref()))
}

async fn sku_text(
    conn: &mut PgConnection,
    org: OrganizationId,
    product: ProductId,
    presentation: &str,
    contents: Option<&Contents>,
) -> AppResult<String> {
    let product_label: String = sqlx::query_scalar(
        "SELECT display_label FROM products WHERE organization_id = $1 AND id = $2",
    )
    .bind(org.as_uuid())
    .bind(product.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("product"))?;
    label(
        "presentation",
        sku_label(&product_label, presentation, contents),
    )
}

/// The label a record should carry now. Run at approval: parents are approved by then, so
/// their names are frozen and the label is final.
async fn current_label(
    conn: &mut PgConnection,
    org: OrganizationId,
    record: &CatalogueRecord,
) -> AppResult<Option<String>> {
    Ok(match record {
        CatalogueRecord::Formulation(f) => {
            let ordered: Vec<(IngredientId, Strength)> = f
                .ingredients
                .iter()
                .map(|i| (i.ingredient_id, i.strength.clone()))
                .collect();
            Some(formulation_text(conn, org, &ordered, f.dosage_form, f.release_type).await?)
        }
        CatalogueRecord::Product(p) => {
            let shape = ProductShape::new(p.kind, p.formulation_id, p.device_attributes.clone())
                .map_err(corrupt)?;
            Some(
                product_text(
                    conn,
                    org,
                    &shape,
                    p.manufacturer_id,
                    p.brand_id,
                    p.name.as_deref(),
                )
                .await?,
            )
        }
        CatalogueRecord::Sku(s) => Some(
            sku_text(
                conn,
                org,
                s.product_id,
                &s.presentation,
                s.contents.as_ref(),
            )
            .await?,
        ),
        _ => None,
    })
}

// ---------------------------------------------------------------------------
// Writing drafts
// ---------------------------------------------------------------------------

fn write_error(entity: CatalogueEntity) -> impl Fn(sqlx::Error) -> AppError {
    move |e| match constraint(&e) {
        Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
            code: "DUPLICATE_CODE",
            message: match entity {
                CatalogueEntity::Brand => {
                    "this manufacturer already has a brand with that name".into()
                }
                CatalogueEntity::Ingredient => "an ingredient with that name already exists".into(),
                other => format!("a {other} with that name already exists"),
            },
        },
        Some((c, name)) if c == FOREIGN_KEY_VIOLATION && name == "skus_base_unit_known" => {
            AppError::field("base_unit", "is not in this organization's unit list")
        }
        Some((c, name)) if c == CHECK_VIOLATION && name == "skus_base_unit_discrete" => {
            AppError::field(
                "base_unit",
                "must be a discrete unit; measured stock is not supported yet",
            )
        }
        Some((c, name)) if c == FOREIGN_KEY_VIOLATION => {
            let parent = [
                "manufacturer",
                "brand",
                "formulation",
                "product",
                "ingredient",
            ]
            .into_iter()
            .find(|p| name.contains(p))
            .unwrap_or("record");
            AppError::NotFound(parent)
        }
        Some((c, name)) if c == CHECK_VIOLATION && name == "products_brand_manufacturer" => {
            AppError::field("brand_id", "the brand belongs to a different manufacturer")
        }
        _ => db(e),
    }
}

async fn write_ingredient(
    conn: &mut PgConnection,
    org: OrganizationId,
    actor: UserId,
    id: Uuid,
    new: &NewIngredient,
    insert: bool,
) -> AppResult<()> {
    let sql = if insert {
        "INSERT INTO ingredients (id, organization_id, name, normalized_name, created_by, updated_by)
         VALUES ($1, $2, $3, $4, $5, $5)"
    } else {
        "UPDATE ingredients SET name = $3, normalized_name = $4, updated_by = $5,
                updated_at = now(), version = version + 1
         WHERE id = $1 AND organization_id = $2"
    };
    sqlx::query(sql)
        .bind(id)
        .bind(org.as_uuid())
        .bind(&new.name)
        .bind(&new.normalized_name)
        .bind(actor.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(write_error(CatalogueEntity::Ingredient))?;
    Ok(())
}

async fn write_manufacturer(
    conn: &mut PgConnection,
    org: OrganizationId,
    actor: UserId,
    id: Uuid,
    new: &NewManufacturer,
    insert: bool,
) -> AppResult<()> {
    let sql = if insert {
        "INSERT INTO manufacturers
             (id, organization_id, name, normalized_name, country_code, created_by, updated_by)
         VALUES ($1, $2, $3, $4, $6, $5, $5)"
    } else {
        "UPDATE manufacturers SET name = $3, normalized_name = $4, country_code = $6,
                updated_by = $5, updated_at = now(), version = version + 1
         WHERE id = $1 AND organization_id = $2"
    };
    sqlx::query(sql)
        .bind(id)
        .bind(org.as_uuid())
        .bind(&new.name)
        .bind(&new.normalized_name)
        .bind(actor.as_uuid())
        .bind(new.country_code.as_deref())
        .execute(&mut *conn)
        .await
        .map_err(write_error(CatalogueEntity::Manufacturer))?;
    Ok(())
}

async fn write_brand(
    conn: &mut PgConnection,
    org: OrganizationId,
    actor: UserId,
    id: Uuid,
    new: &NewBrand,
    insert: bool,
) -> AppResult<()> {
    let sql = if insert {
        "INSERT INTO brands
             (id, organization_id, name, normalized_name, manufacturer_id, created_by, updated_by)
         VALUES ($1, $2, $3, $4, $6, $5, $5)"
    } else {
        "UPDATE brands SET name = $3, normalized_name = $4, manufacturer_id = $6,
                updated_by = $5, updated_at = now(), version = version + 1
         WHERE id = $1 AND organization_id = $2"
    };
    sqlx::query(sql)
        .bind(id)
        .bind(org.as_uuid())
        .bind(&new.name)
        .bind(&new.normalized_name)
        .bind(actor.as_uuid())
        .bind(new.manufacturer_id.map(|m| m.as_uuid()))
        .execute(&mut *conn)
        .await
        .map_err(write_error(CatalogueEntity::Brand))?;
    Ok(())
}

async fn write_formulation(
    conn: &mut PgConnection,
    org: OrganizationId,
    actor: UserId,
    id: Uuid,
    new: &NewFormulation,
    insert: bool,
) -> AppResult<String> {
    let identity = &new.identity;
    // Entered order for the label; the identity itself is sorted by ID.
    let strengths: HashMap<IngredientId, &Strength> = identity
        .ingredients()
        .iter()
        .map(|(i, s)| (*i, s))
        .collect();
    let ordered: Vec<(IngredientId, Strength)> = new
        .label_order
        .iter()
        .filter_map(|i| strengths.get(i).map(|s| (*i, (*s).clone())))
        .collect();
    if ordered.len() != identity.ingredients().len() {
        return Err(AppError::internal(
            "formulation label order does not match its ingredients",
        ));
    }
    let text = formulation_text(conn, org, &ordered, identity.form(), identity.release()).await?;
    let key = identity.key();
    let sql = if insert {
        "INSERT INTO formulations (id, organization_id, dosage_form, route, release_type,
                                   display_label, identity_key, created_by, updated_by)
         VALUES ($1, $2, $3::dosage_form, $4::administration_route, $5::release_type,
                 $6, $7, $8, $8)"
    } else {
        "UPDATE formulations SET dosage_form = $3::dosage_form,
                route = $4::administration_route, release_type = $5::release_type,
                display_label = $6, identity_key = $7, updated_by = $8, updated_at = now(),
                version = version + 1
         WHERE id = $1 AND organization_id = $2"
    };
    sqlx::query(sql)
        .bind(id)
        .bind(org.as_uuid())
        .bind(identity.form().as_str())
        .bind(identity.route().as_str())
        .bind(identity.release().as_str())
        .bind(&text)
        .bind(&key)
        .bind(actor.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(write_error(CatalogueEntity::Formulation))?;
    if !insert {
        sqlx::query("DELETE FROM formulation_ingredients WHERE formulation_id = $1")
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(db)?;
    }
    for (position, (ingredient, strength)) in (1_i16..).zip(&ordered) {
        let per = strength.per();
        sqlx::query(
            "INSERT INTO formulation_ingredients
                 (organization_id, formulation_id, ingredient_id, amount, unit,
                  per_amount, per_unit, position)
             VALUES ($1, $2, $3, $4::numeric, $5::measurement_unit,
                     $6::numeric, $7::measurement_unit, $8)",
        )
        .bind(org.as_uuid())
        .bind(id)
        .bind(ingredient.as_uuid())
        .bind(strength.amount().to_string())
        .bind(strength.unit().as_str())
        .bind(per.map(|(a, _)| a.to_string()))
        .bind(per.map(|(_, u)| u.as_str()))
        .bind(position)
        .execute(&mut *conn)
        .await
        .map_err(write_error(CatalogueEntity::Ingredient))?;
    }
    Ok(key)
}

async fn write_product(
    conn: &mut PgConnection,
    org: OrganizationId,
    actor: UserId,
    id: Uuid,
    new: &NewProduct,
    insert: bool,
) -> AppResult<String> {
    let text = product_text(
        conn,
        org,
        &new.shape,
        new.manufacturer_id,
        new.brand_id,
        new.name.as_deref(),
    )
    .await?;
    let key = product_key(
        &new.shape,
        new.manufacturer_id,
        new.brand_id,
        new.name.as_deref().unwrap_or_default(),
    );
    let (formulation, device) = match &new.shape {
        ProductShape::Medicine { formulation } => (Some(formulation.as_uuid()), None),
        ProductShape::Device { attributes } => (
            None,
            Some(serde_json::to_value(attributes).map_err(AppError::internal)?),
        ),
        ProductShape::Other => (None, None),
    };
    let sql = if insert {
        "INSERT INTO products (id, organization_id, product_kind, formulation_id,
                               manufacturer_id, brand_id, device_attributes, name,
                               original_label, display_label, identity_key,
                               created_by, updated_by)
         VALUES ($1, $2, $3::product_kind, $4, $5, $6, $7, $8, $9, $10, $11, $12, $12)"
    } else {
        "UPDATE products SET product_kind = $3::product_kind, formulation_id = $4,
                manufacturer_id = $5, brand_id = $6, device_attributes = $7, name = $8,
                original_label = $9, display_label = $10, identity_key = $11,
                updated_by = $12, updated_at = now(), version = version + 1
         WHERE id = $1 AND organization_id = $2"
    };
    sqlx::query(sql)
        .bind(id)
        .bind(org.as_uuid())
        .bind(new.shape.kind().as_str())
        .bind(formulation)
        .bind(new.manufacturer_id.as_uuid())
        .bind(new.brand_id.map(|b| b.as_uuid()))
        .bind(device)
        .bind(new.name.as_deref())
        .bind(new.original_label.as_ref().map(OriginalLabel::as_str))
        .bind(&text)
        .bind(&key)
        .bind(actor.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(write_error(CatalogueEntity::Product))?;
    Ok(key)
}

async fn write_sku(
    conn: &mut PgConnection,
    org: OrganizationId,
    actor: UserId,
    id: Uuid,
    new: &NewSku,
    insert: bool,
) -> AppResult<String> {
    let text = sku_text(
        conn,
        org,
        new.product_id,
        &new.presentation,
        new.contents.as_ref(),
    )
    .await?;
    let key = sku_key(new.product_id, &new.presentation, new.contents.as_ref());
    let sql = if insert {
        "INSERT INTO skus (id, organization_id, product_id, base_unit, presentation,
                           contents_amount, contents_unit, display_label, identity_key,
                           created_by, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6::numeric, $7::measurement_unit, $8, $9, $10, $10)"
    } else {
        "UPDATE skus SET product_id = $3, base_unit = $4, presentation = $5,
                contents_amount = $6::numeric, contents_unit = $7::measurement_unit,
                display_label = $8, identity_key = $9, updated_by = $10, updated_at = now(),
                version = version + 1
         WHERE id = $1 AND organization_id = $2"
    };
    sqlx::query(sql)
        .bind(id)
        .bind(org.as_uuid())
        .bind(new.product_id.as_uuid())
        .bind(&new.base_unit)
        .bind(&new.presentation)
        .bind(new.contents.as_ref().map(|c| c.amount().to_string()))
        .bind(new.contents.as_ref().map(|c| c.unit().as_str()))
        .bind(&text)
        .bind(&key)
        .bind(actor.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(write_error(CatalogueEntity::Sku))?;
    Ok(key)
}

/// Inserts or replaces a draft's row(s); returns the identity key where the kind has one.
async fn write_draft(
    conn: &mut PgConnection,
    org: OrganizationId,
    actor: UserId,
    id: Uuid,
    draft: &CatalogueDraft,
    insert: bool,
) -> AppResult<Option<String>> {
    Ok(match draft {
        CatalogueDraft::Ingredient(new) => {
            write_ingredient(conn, org, actor, id, new, insert).await?;
            None
        }
        CatalogueDraft::Manufacturer(new) => {
            write_manufacturer(conn, org, actor, id, new, insert).await?;
            None
        }
        CatalogueDraft::Brand(new) => {
            write_brand(conn, org, actor, id, new, insert).await?;
            None
        }
        CatalogueDraft::Formulation(new) => {
            Some(write_formulation(conn, org, actor, id, new, insert).await?)
        }
        CatalogueDraft::Product(new) => {
            Some(write_product(conn, org, actor, id, new, insert).await?)
        }
        CatalogueDraft::Sku(new) => Some(write_sku(conn, org, actor, id, new, insert).await?),
    })
}

fn record_ref(entity: CatalogueEntity, id: Uuid) -> RecordRef {
    match entity {
        CatalogueEntity::Ingredient => RecordRef::Ingredient(IngredientId::from_uuid(id)),
        CatalogueEntity::Manufacturer => RecordRef::Manufacturer(ManufacturerId::from_uuid(id)),
        CatalogueEntity::Brand => RecordRef::Brand(BrandId::from_uuid(id)),
        CatalogueEntity::Formulation => RecordRef::Formulation(FormulationId::from_uuid(id)),
        CatalogueEntity::Product => RecordRef::Product(ProductId::from_uuid(id)),
        CatalogueEntity::Sku => RecordRef::Sku(SkuId::from_uuid(id)),
    }
}

// ---------------------------------------------------------------------------
// Duplicate flags
// ---------------------------------------------------------------------------

/// Transaction-lock key for one identity: `catalogue-identity:<org>:<entity>:<identity_key>`.
fn identity_lock_key(org: OrganizationId, entity: CatalogueEntity, key: &str) -> String {
    format!("catalogue-identity:{org}:{entity}:{key}")
}

/// Drops flags involving this record whose two sides no longer share an identity key (the
/// draft was edited), then flags it against every other record with its new key.
async fn refresh_flags(
    conn: &mut PgConnection,
    org: OrganizationId,
    entity: CatalogueEntity,
    id: Uuid,
    key: &str,
) -> AppResult<()> {
    let tbl = table(entity);
    sqlx::query(AssertSqlSafe(format!(
        "DELETE FROM catalogue_duplicate_flags f
         WHERE f.organization_id = $1 AND f.entity = $2::catalogue_entity
           AND (f.entity_id = $3 OR f.candidate_id = $3)
           AND NOT EXISTS (
               SELECT 1 FROM {tbl} a JOIN {tbl} b ON a.identity_key = b.identity_key
               WHERE a.id = f.entity_id AND b.id = f.candidate_id)"
    )))
    .bind(org.as_uuid())
    .bind(entity.as_str())
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    // Under READ COMMITTED two writers of the same identity cannot see each other's
    // uncommitted rows, so both would miss the twin. Serializing per key until commit makes
    // the later writer see the earlier one. Other writers (e.g. 2d import) use the same key.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(identity_lock_key(org, entity, key))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    let candidates: Vec<Uuid> = sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT id FROM {tbl}
         WHERE organization_id = $1 AND identity_key = $2 AND id <> $3
         ORDER BY id LIMIT $4"
    )))
    .bind(org.as_uuid())
    .bind(key)
    .bind(id)
    .bind(MAX_FLAG_CANDIDATES)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for candidate in candidates {
        // An answer already given for this pair stands while the keys still match.
        sqlx::query(
            "INSERT INTO catalogue_duplicate_flags
                 (id, organization_id, entity, entity_id, candidate_id, reason)
             VALUES ($1, $2, $3::catalogue_entity, $4, $5, 'same_identity')
             ON CONFLICT (organization_id, entity, entity_id, candidate_id) DO NOTHING",
        )
        .bind(DuplicateFlagId::new().as_uuid())
        .bind(org.as_uuid())
        .bind(entity.as_str())
        .bind(id)
        .bind(candidate)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

fn flag_row(row: &PgRow) -> AppResult<DuplicateFlag> {
    let resolved_by: Option<Uuid> = row.try_get("resolved_by").map_err(db)?;
    Ok(DuplicateFlag {
        id: DuplicateFlagId::from_uuid(row.try_get("id").map_err(db)?),
        entity: stored_enum(row, "entity")?,
        entity_id: row.try_get("entity_id").map_err(db)?,
        candidate_id: row.try_get("candidate_id").map_err(db)?,
        reason: row.try_get("reason").map_err(db)?,
        resolution: stored_enum(row, "resolution")?,
        resolved_by: resolved_by.map(UserId::from_uuid),
        resolved_at: row.try_get("resolved_at").map_err(db)?,
        resolution_note: row.try_get("resolution_note").map_err(db)?,
        created_at: row.try_get("created_at").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
    })
}

const FLAG_COLUMNS: &str = "id, entity::text AS entity, entity_id, candidate_id, reason, \
     resolution::text AS resolution, resolved_by, resolved_at, resolution_note, created_at, \
     version";

// ---------------------------------------------------------------------------
// Review context
// ---------------------------------------------------------------------------

/// `created_by`, `submitted_by` and every actor who created, edited or submitted the record.
/// Audit events are needed because `updated_by` keeps only the last editor.
async fn makers(
    conn: &mut PgConnection,
    org: OrganizationId,
    entity: CatalogueEntity,
    id: Uuid,
) -> AppResult<Vec<UserId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT DISTINCT maker FROM (
             SELECT created_by AS maker FROM {tbl} WHERE organization_id = $1 AND id = $2
             UNION ALL
             SELECT submitted_by FROM {tbl} WHERE organization_id = $1 AND id = $2
             UNION ALL
             SELECT actor_user_id FROM audit_events
             WHERE organization_id = $1 AND object_type = $3 AND object_id = $2
               AND action = ANY($4)
         ) m WHERE maker IS NOT NULL",
        tbl = table(entity)
    )))
    .bind(org.as_uuid())
    .bind(id)
    .bind(entity.as_str())
    .bind(
        ["created", "updated", "submitted"]
            .map(|step| format!("catalogue.{entity}.{step}"))
            .to_vec(),
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    Ok(ids.into_iter().map(UserId::from_uuid).collect())
}

async fn unapproved_parents(
    conn: &mut PgConnection,
    entity: CatalogueEntity,
    id: Uuid,
) -> AppResult<Vec<CatalogueEntity>> {
    let sql = match entity {
        CatalogueEntity::Ingredient | CatalogueEntity::Manufacturer => return Ok(Vec::new()),
        CatalogueEntity::Brand => {
            "SELECT 'manufacturer' FROM brands b JOIN manufacturers m ON m.id = b.manufacturer_id
             WHERE b.id = $1 AND m.status <> 'approved'"
        }
        CatalogueEntity::Formulation => {
            "SELECT DISTINCT 'ingredient' FROM formulation_ingredients fi
             JOIN ingredients i ON i.id = fi.ingredient_id
             WHERE fi.formulation_id = $1 AND i.status <> 'approved'"
        }
        CatalogueEntity::Product => {
            "SELECT 'formulation' FROM products p JOIN formulations f ON f.id = p.formulation_id
             WHERE p.id = $1 AND f.status <> 'approved'
             UNION ALL
             SELECT 'manufacturer' FROM products p JOIN manufacturers m ON m.id = p.manufacturer_id
             WHERE p.id = $1 AND m.status <> 'approved'
             UNION ALL
             SELECT 'brand' FROM products p JOIN brands b ON b.id = p.brand_id
             WHERE p.id = $1 AND b.status <> 'approved'"
        }
        CatalogueEntity::Sku => {
            "SELECT 'product' FROM skus s JOIN products p ON p.id = s.product_id
             WHERE s.id = $1 AND p.status <> 'approved'"
        }
    };
    let names: Vec<String> = sqlx::query_scalar(sql)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
    names.iter().map(|n| n.parse().map_err(corrupt)).collect()
}

async fn review_context(
    conn: &mut PgConnection,
    org: OrganizationId,
    record: &CatalogueRecord,
) -> AppResult<ReviewContext> {
    let target = record.record_ref();
    let (entity, id) = (target.entity(), target.uuid());
    // Only flags raised on this record block it (ADR 0009 §5, 2a.5 review).
    let blocking: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM catalogue_duplicate_flags
         WHERE organization_id = $1 AND entity = $2::catalogue_entity AND entity_id = $3
           AND resolution IN ('open', 'duplicate')",
    )
    .bind(org.as_uuid())
    .bind(entity.as_str())
    .bind(id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let missing = match record {
        CatalogueRecord::Formulation(f) if f.ingredients.is_empty() => vec!["ingredients"],
        _ => Vec::new(),
    };
    Ok(ReviewContext {
        status: record.state().status,
        makers: makers(conn, org, entity, id).await?,
        unapproved_parents: unapproved_parents(conn, entity, id).await?,
        blocking_duplicate_flags: u32::try_from(blocking).unwrap_or(u32::MAX),
        missing,
    })
}

fn past_tense(action: ReviewAction) -> &'static str {
    match action {
        ReviewAction::Submit => "submitted",
        ReviewAction::Approve => "approved",
        ReviewAction::Reject => "rejected",
        ReviewAction::Deactivate => "deactivated",
    }
}

// ---------------------------------------------------------------------------
// Port
// ---------------------------------------------------------------------------

impl CatalogueStore for PgDirectory {
    async fn create_draft(
        &self,
        meta: &CommandMeta,
        draft: &CatalogueDraft,
    ) -> AppResult<CatalogueRecord> {
        let actor = user(meta)?;
        let entity = draft.entity();
        let scope = format!("catalogue.{entity}.create");
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(record) = claim(&mut tx, meta, &scope).await? {
            return Ok(record);
        }
        let id = Uuid::now_v7();
        if let Some(key) = write_draft(&mut tx, org, actor, id, draft, true).await? {
            refresh_flags(&mut tx, org, entity, id, &key).await?;
        }
        let record = load_locked(&mut tx, org, record_ref(entity, id)).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: &format!("catalogue.{entity}.created"),
                object_type: entity.as_str(),
                object_id: Some(id),
                reason: None,
                changes: json!({"after": record}),
            },
        )
        .await?;
        complete(&mut tx, meta, &scope, &record).await?;
        tx.commit().await.map_err(db)?;
        Ok(record)
    }

    async fn update_draft(
        &self,
        meta: &CommandMeta,
        target: RecordRef,
        expected_version: i32,
        draft: &CatalogueDraft,
    ) -> AppResult<CatalogueRecord> {
        let actor = user(meta)?;
        let entity = target.entity();
        if draft.entity() != entity {
            return Err(AppError::internal("draft kind does not match the record"));
        }
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before = load_locked(&mut tx, org, target).await?;
        check_version(before.state().version, expected_version)?;
        ensure_draft(before.state().status)?;
        if let Some(key) = write_draft(&mut tx, org, actor, target.uuid(), draft, false).await? {
            refresh_flags(&mut tx, org, entity, target.uuid(), &key).await?;
        }
        let after = load_locked(&mut tx, org, target).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: &format!("catalogue.{entity}.updated"),
                object_type: entity.as_str(),
                object_id: Some(target.uuid()),
                reason: None,
                changes: json!({"before": before, "after": after}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn review(
        &self,
        meta: &CommandMeta,
        target: RecordRef,
        request: &ReviewRequest,
    ) -> AppResult<CatalogueRecord> {
        let actor = user(meta)?;
        if actor != request.actor {
            return Err(AppError::internal(
                "review actor differs from the command actor",
            ));
        }
        let entity = target.entity();
        let scope = format!("catalogue.{entity}.review");
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(record) = claim(&mut tx, meta, &scope).await? {
            return Ok(record);
        }
        let before = load_locked(&mut tx, org, target).await?;
        let context = review_context(&mut tx, org, &before).await?;
        let outcome = decide_review(&context, request)?;
        let refreshed = if request.action == ReviewAction::Approve {
            current_label(&mut tx, org, &before).await?
        } else {
            None
        };
        let label_column = if has_identity_key(entity) {
            ", display_label = COALESCE($6, display_label)"
        } else {
            ""
        };
        // Reject clears the submitter: the next submit names whoever sends it again. Every
        // earlier submitter stays a maker through the audit trail.
        sqlx::query(AssertSqlSafe(format!(
            "UPDATE {} SET status = $3::catalogue_status, version = version + 1,
                    updated_at = now(),
                    submitted_by = CASE $4 WHEN 'submit' THEN $5
                                           WHEN 'reject' THEN NULL ELSE submitted_by END,
                    submitted_at = CASE $4 WHEN 'submit' THEN now()
                                           WHEN 'reject' THEN NULL ELSE submitted_at END,
                    approved_by = CASE $4 WHEN 'approve' THEN $5 ELSE approved_by END,
                    approved_at = CASE $4 WHEN 'approve' THEN now() ELSE approved_at END{label_column}
             WHERE organization_id = $1 AND id = $2",
            table(entity)
        )))
        .bind(org.as_uuid())
        .bind(target.uuid())
        .bind(outcome.status.as_str())
        .bind(request.action.as_str())
        .bind(actor.as_uuid())
        .bind(refreshed)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "INSERT INTO catalogue_reviews (id, organization_id, entity, entity_id, action,
                                            from_status, to_status, actor_user_id, comment)
             VALUES ($1, $2, $3::catalogue_entity, $4, $5::review_action,
                     $6::catalogue_status, $7::catalogue_status, $8, $9)",
        )
        .bind(Uuid::now_v7())
        .bind(org.as_uuid())
        .bind(entity.as_str())
        .bind(target.uuid())
        .bind(request.action.as_str())
        .bind(context.status.as_str())
        .bind(outcome.status.as_str())
        .bind(actor.as_uuid())
        .bind(outcome.comment.as_deref())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = load_locked(&mut tx, org, target).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: &format!("catalogue.{entity}.{}", past_tense(request.action)),
                object_type: entity.as_str(),
                object_id: Some(target.uuid()),
                reason: outcome.comment.as_deref(),
                changes: json!({
                    "before": {"status": context.status},
                    "after": {"status": outcome.status},
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, &scope, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn get(
        &self,
        organization: OrganizationId,
        target: RecordRef,
    ) -> AppResult<Option<CatalogueRecord>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, target, false).await
    }

    async fn list(
        &self,
        organization: OrganizationId,
        entity: CatalogueEntity,
        statuses: &[CatalogueStatus],
        page: Page,
    ) -> AppResult<Paged<CatalogueRecord>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {}, {STATE_COLUMNS} FROM {}
             WHERE organization_id = $1 AND status = ANY($2::catalogue_status[])
               AND ($3::uuid IS NULL OR id > $3)
             ORDER BY id LIMIT $4",
            columns(entity),
            table(entity)
        )))
        .bind(organization.as_uuid())
        .bind(statuses.iter().map(|s| s.as_str()).collect::<Vec<_>>())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|row| record_row(entity, row))
            .collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        attach_ingredients(&mut conn, &mut items).await?;
        let next_cursor = if more {
            items.last().map(|r| r.record_ref().uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn list_duplicate_flags(
        &self,
        organization: OrganizationId,
        target: RecordRef,
    ) -> AppResult<Vec<DuplicateFlag>> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {FLAG_COLUMNS} FROM catalogue_duplicate_flags
             WHERE organization_id = $1 AND entity = $2::catalogue_entity
               AND (entity_id = $3 OR candidate_id = $3)
             ORDER BY created_at DESC, id DESC LIMIT 200"
        )))
        .bind(organization.as_uuid())
        .bind(target.entity().as_str())
        .bind(target.uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(flag_row).collect()
    }

    async fn resolve_duplicate_flag(
        &self,
        meta: &CommandMeta,
        flag: DuplicateFlagId,
        expected_version: i32,
        resolution: &FlagResolution,
    ) -> AppResult<DuplicateFlag> {
        let actor = user(meta)?;
        if actor != resolution.actor || resolution.resolution == DuplicateResolution::Open {
            return Err(AppError::internal("invalid duplicate flag resolution"));
        }
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {FLAG_COLUMNS} FROM catalogue_duplicate_flags
             WHERE organization_id = $1 AND id = $2 FOR UPDATE"
        )))
        .bind(org.as_uuid())
        .bind(flag.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("duplicate flag"))?;
        let before = flag_row(&row)?;
        check_version(before.version, expected_version)?;
        let makers = makers(&mut tx, org, before.entity, before.entity_id).await?;
        decide_resolution(before.resolution, &makers, resolution)?;
        let row = sqlx::query(AssertSqlSafe(format!(
            "UPDATE catalogue_duplicate_flags
             SET resolution = $3::duplicate_resolution, resolved_by = $4, resolved_at = now(),
                 resolution_note = $5, version = version + 1
             WHERE organization_id = $1 AND id = $2
             RETURNING {FLAG_COLUMNS}"
        )))
        .bind(org.as_uuid())
        .bind(flag.as_uuid())
        .bind(resolution.resolution.as_str())
        .bind(actor.as_uuid())
        .bind(resolution.note.as_deref())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let after = flag_row(&row)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "catalogue.duplicate_flag.resolved",
                object_type: "duplicate_flag",
                object_id: Some(flag.as_uuid()),
                reason: resolution.note.as_deref(),
                changes: json!({
                    "entity": after.entity,
                    "entity_id": after.entity_id,
                    "candidate_id": after.candidate_id,
                    "before": {"resolution": before.resolution},
                    "after": {"resolution": after.resolution},
                }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }
}

#[cfg(test)]
mod tests {
    use medina_domain::catalogue::classification::{ProductKind, Route};

    use super::*;

    #[test]
    fn every_kind_has_a_table_and_columns() {
        for entity in CatalogueEntity::ALL {
            assert!(table(*entity).ends_with('s'));
            assert!(columns(*entity).starts_with("id, "));
        }
        assert!(has_identity_key(CatalogueEntity::Sku));
        assert!(!has_identity_key(CatalogueEntity::Brand));
    }

    #[test]
    fn identity_locks_are_per_organization_kind_and_key() {
        let org = OrganizationId::new();
        let key = identity_lock_key(org, CatalogueEntity::Product, "k");
        assert_eq!(key, format!("catalogue-identity:{org}:product:k"));
        assert_ne!(key, identity_lock_key(org, CatalogueEntity::Sku, "k"));
        assert_ne!(
            key,
            identity_lock_key(OrganizationId::new(), CatalogueEntity::Product, "k")
        );
    }

    #[test]
    fn labels_are_bounded_not_truncated() {
        assert_eq!(label("name", "x".repeat(500)), Ok("x".repeat(500)));
        assert!(matches!(
            label("name", "x".repeat(501)),
            Err(AppError::Validation(_))
        ));
    }

    #[test]
    fn stored_kinds_parse() {
        assert_eq!(
            "device".parse::<ProductKind>().ok(),
            Some(ProductKind::Device)
        );
        assert!("tablet".parse::<Route>().is_err());
    }
}
