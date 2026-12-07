//! Selling prices and price change requests (BD-04, BD-42). Prices are put on the list only
//! by approving a change, in the approval's transaction, after checking each price against
//! the approved pricing setting and the weighted-average cost at that moment.

use medina_application::context::CommandMeta;
use medina_application::ports::pricing::{
    ListedPrice, NewPriceChange, NewPriceLine, PriceChange, PriceChangeEdit, PriceChangeFilter,
    PriceChangeLine, PriceChangePage, PriceChangeStep, PriceStore, PricedSku, SaleUnit, SkuPrice,
    SkuPricePage,
};
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::naming::StockCode;
use medina_domain::pricing::{self, CostBasis, PriceLevel, Seller};
use medina_domain::settings::{ProposalAction, ProposalStatus, SettingKey};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, OrganizationId, PriceChangeId, PriceListId, ProductId, SettingProposalId, SkuId,
    SkuPriceId, SkuUomId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::support::{AuditEntry, Claim, audit_meta, check_version, claim, complete, db};

const OBJECT: &str = "price_change";

/// The zone a date is read in without a branch: the main warehouse's, else the branches'
/// default (`branches.timezone`).
const HOME_ZONE: &str = "COALESCE(
    (SELECT timezone FROM branches WHERE organization_id = $1 AND kind = 'main_warehouse'),
    'Africa/Nairobi')";

const CHANGE_COLUMNS: &str = "id, number, price_list_id, \
    (SELECT branch_id FROM price_lists l WHERE l.id = price_changes.price_list_id) AS branch_id, \
    sku_id, status::text AS status, \
    effective_from, reason, created_by, created_at, updated_by, updated_at, submitted_by, \
    submitted_at, decided_by, decided_at, decision_comment, settings_proposal_id, \
    average_cost_at_decision::text AS average_cost_at_decision, below_minimum_overridden, version";

const PRICE_SELECT: &str = "SELECT p.id, l.branch_id, p.level::text AS level, p.unit_code,
        p.base_quantity, p.price::text AS price, p.effective_from, p.price_change_id,
        c.number AS change_number, p.approved_by, p.approved_at
    FROM sku_prices p
    JOIN price_lists l ON l.id = p.price_list_id
    JOIN price_changes c ON c.id = p.price_change_id";

/// The lists a branch reads: its own, then the organization's. Without a branch (`$4`
/// null), the organization's only.
const LISTS_AT: &str = "(l.kind = 'organization' OR l.branch_id = $4)";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("prices are changed by a signed-in person".into()))
}

fn decimal(text: &str) -> AppResult<Decimal> {
    Decimal::from_str_exact(text).map_err(AppError::internal)
}

fn opt_decimal(row: &PgRow, column: &str) -> AppResult<Option<Decimal>> {
    let text: Option<String> = row.try_get(column).map_err(db)?;
    text.as_deref().map(decimal).transpose()
}

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse().map_err(AppError::internal)
}

fn price_row(row: &PgRow) -> AppResult<SkuPrice> {
    let level: String = row.try_get("level").map_err(db)?;
    let price: String = row.try_get("price").map_err(db)?;
    let branch: Option<Uuid> = row.try_get("branch_id").map_err(db)?;
    Ok(SkuPrice {
        id: SkuPriceId::from_uuid(row.try_get("id").map_err(db)?),
        branch_id: branch.map(BranchId::from_uuid),
        level: stored(&level)?,
        unit_code: row.try_get("unit_code").map_err(db)?,
        base_quantity: row.try_get("base_quantity").map_err(db)?,
        price: decimal(&price)?,
        effective_from: row.try_get("effective_from").map_err(db)?,
        price_change_id: PriceChangeId::from_uuid(row.try_get("price_change_id").map_err(db)?),
        price_change_number: row.try_get("change_number").map_err(db)?,
        approved_by: UserId::from_uuid(row.try_get("approved_by").map_err(db)?),
        approved_at: row.try_get("approved_at").map_err(db)?,
    })
}

fn line_row(row: &PgRow) -> AppResult<PriceChangeLine> {
    let level: String = row.try_get("level").map_err(db)?;
    let requested: String = row.try_get("requested_price").map_err(db)?;
    let price: String = row.try_get("price").map_err(db)?;
    Ok(PriceChangeLine {
        line_no: row.try_get("line_no").map_err(db)?,
        sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
        level: stored(&level)?,
        unit_code: row.try_get("unit_code").map_err(db)?,
        sku_uom_id: SkuUomId::from_uuid(row.try_get("sku_uom_id").map_err(db)?),
        base_quantity: row.try_get("base_quantity").map_err(db)?,
        requested_price: decimal(&requested)?,
        price: decimal(&price)?,
        minimum_price: opt_decimal(row, "minimum_price")?,
        below_minimum: row.try_get("below_minimum").map_err(db)?,
        average_cost: opt_decimal(row, "average_cost")?,
    })
}

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PriceChangeId,
    lock: bool,
) -> AppResult<Option<PriceChange>> {
    let lock = if lock { " FOR UPDATE" } else { "" };
    let Some(row) = sqlx::query(AssertSqlSafe(format!(
        "SELECT {CHANGE_COLUMNS} FROM price_changes WHERE organization_id = $1 AND id = $2{lock}"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let lines = sqlx::query(
        "SELECT line_no, sku_id, level::text AS level, unit_code, sku_uom_id, base_quantity,
                requested_price::text AS requested_price, price::text AS price,
                minimum_price::text AS minimum_price, below_minimum,
                average_cost::text AS average_cost
         FROM price_change_lines WHERE organization_id = $1 AND price_change_id = $2
         ORDER BY line_no",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(line_row)
    .collect::<AppResult<Vec<_>>>()?;
    let user = |c: &str| -> AppResult<Option<UserId>> {
        let id: Option<Uuid> = row.try_get(c).map_err(db)?;
        Ok(id.map(UserId::from_uuid))
    };
    let status: String = row.try_get("status").map_err(db)?;
    let settings: Option<Uuid> = row.try_get("settings_proposal_id").map_err(db)?;
    let branch: Option<Uuid> = row.try_get("branch_id").map_err(db)?;
    Ok(Some(PriceChange {
        id,
        number: row.try_get("number").map_err(db)?,
        price_list_id: PriceListId::from_uuid(row.try_get("price_list_id").map_err(db)?),
        branch_id: branch.map(BranchId::from_uuid),
        sku_id: row
            .try_get::<Option<Uuid>, _>("sku_id")
            .map_err(db)?
            .map(SkuId::from_uuid),
        status: stored(&status)?,
        effective_from: row.try_get("effective_from").map_err(db)?,
        reason: row.try_get("reason").map_err(db)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        updated_by: UserId::from_uuid(row.try_get("updated_by").map_err(db)?),
        updated_at: row.try_get("updated_at").map_err(db)?,
        submitted_by: user("submitted_by")?,
        submitted_at: row.try_get("submitted_at").map_err(db)?,
        decided_by: user("decided_by")?,
        decided_at: row.try_get("decided_at").map_err(db)?,
        decision_comment: row.try_get("decision_comment").map_err(db)?,
        settings_proposal_id: settings.map(SettingProposalId::from_uuid),
        average_cost_at_decision: opt_decimal(&row, "average_cost_at_decision")?,
        below_minimum_overridden: row.try_get("below_minimum_overridden").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
        lines,
    }))
}

async fn insert_lines(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PriceChangeId,
    lines: &[NewPriceLine],
) -> AppResult<()> {
    for (i, l) in lines.iter().enumerate() {
        sqlx::query(
            "INSERT INTO price_change_lines (price_change_id, organization_id, line_no, level,
                 unit_code, sku_uom_id, base_quantity, requested_price, price, sku_id)
             VALUES ($1, $2, $3, $4::price_level, $5, $6, $7, $8::numeric, $9::numeric, $10)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(i32::try_from(i + 1).map_err(AppError::internal)?)
        .bind(l.level.as_str())
        .bind(&l.unit_code)
        .bind(l.sku_uom_id.as_uuid())
        .bind(l.base_quantity)
        .bind(l.requested_price.to_string())
        .bind(l.price.to_string())
        .bind(l.sku.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

fn lines_audit(lines: &[PriceChangeLine]) -> serde_json::Value {
    json!(
        lines
            .iter()
            .map(|l| json!({
                "level": l.level, "unit_code": l.unit_code, "base_quantity": l.base_quantity,
                "requested_price": l.requested_price.to_string(), "price": l.price.to_string(),
                "minimum_price": l.minimum_price.map(|m| m.to_string()),
                "below_minimum": l.below_minimum,
            }))
            .collect::<Vec<_>>()
    )
}

async fn latest_local_date_in(conn: &mut PgConnection, org: OrganizationId) -> AppResult<Date> {
    sqlx::query_scalar(
        "SELECT COALESCE(max((now() AT TIME ZONE timezone)::date),
                         (now() AT TIME ZONE 'Africa/Nairobi')::date)
         FROM branches WHERE organization_id = $1 AND active",
    )
    .bind(org.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)
}

/// Everyone who drafted, edited or submitted the change.
async fn makers(
    conn: &mut PgConnection,
    org: OrganizationId,
    c: &PriceChange,
) -> AppResult<Vec<UserId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT actor_user_id FROM audit_events
         WHERE organization_id = $1 AND object_type = $2 AND object_id = $3
           AND action = ANY($4) AND actor_user_id IS NOT NULL",
    )
    .bind(org.as_uuid())
    .bind(OBJECT)
    .bind(c.id.as_uuid())
    .bind(
        ["created", "updated", "submitted"]
            .map(|s| format!("pricing.price_change.{s}"))
            .to_vec(),
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut makers: Vec<UserId> = ids.into_iter().map(UserId::from_uuid).collect();
    makers.extend([c.created_by, c.updated_by]);
    makers.extend(c.submitted_by);
    Ok(makers)
}

fn past(action: ProposalAction) -> &'static str {
    match action {
        ProposalAction::Submit => "submitted",
        ProposalAction::Approve => "approved",
        ProposalAction::Reject => "rejected",
        ProposalAction::Withdraw => "withdrawn",
    }
}

fn precondition(code: &'static str, message: String) -> AppError {
    AppError::Precondition { code, message }
}

/// Checks every price against the approved setting and the cost now, records the result on
/// each line and puts the prices on the list. Runs before the status moves to approved.
async fn approve(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    change: &PriceChange,
    step: &PriceChangeStep,
) -> AppResult<serde_json::Value> {
    let org = meta.organization_id;
    let version = super::settings::effective_in(conn, org, SettingKey::Pricing)
        .await?
        .ok_or_else(|| {
            precondition(
                "PRICING_SETTINGS_NOT_APPROVED",
                "no pricing settings are approved yet: finance proposes them and a second \
                 person approves them"
                    .into(),
            )
        })?;
    let settings = medina_application::settings::pricing_of(&version.value)?;
    let today = latest_local_date_in(conn, org).await?;
    if change.effective_from < today {
        return Err(precondition(
            "EFFECTIVE_DATE_PASSED",
            format!(
                "price change {} was to take effect on {}, which has passed; reject it and \
                 propose the prices again",
                change.number, change.effective_from
            ),
        ));
    }
    // A SKU may have been deactivated since the request was drafted (review 2026-12-06).
    let mut skus: Vec<Uuid> = change.lines.iter().map(|l| l.sku_id.as_uuid()).collect();
    skus.sort();
    skus.dedup();
    let statuses = sqlx::query(
        "SELECT id, stock_code, status::text AS status FROM skus
         WHERE organization_id = $1 AND id = ANY($2) ORDER BY id FOR SHARE",
    )
    .bind(org.as_uuid())
    .bind(&skus)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut not_approved = Vec::new();
    for row in &statuses {
        let status: String = row.try_get("status").map_err(db)?;
        if status != "approved" {
            let code: i64 = row.try_get("stock_code").map_err(db)?;
            not_approved.push(
                u64::try_from(code)
                    .ok()
                    .and_then(|n| StockCode::from_sequence(n).ok())
                    .map_or_else(|| code.to_string(), |c| c.to_string()),
            );
        }
    }
    if !not_approved.is_empty() || statuses.len() != skus.len() {
        return Err(AppError::InvalidState(format!(
            "price change {} prices a SKU that is no longer approved ({}); reject it",
            change.number,
            not_approved.join(", ")
        )));
    }
    for l in &change.lines {
        let still: Option<i64> = sqlx::query_scalar(
            "SELECT (numerator / denominator)::bigint FROM sku_uoms
             WHERE organization_id = $1 AND id = $2 AND status = 'approved' AND can_sell",
        )
        .bind(org.as_uuid())
        .bind(l.sku_uom_id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
        if still != Some(l.base_quantity) {
            return Err(precondition(
                "UNIT_CHANGED",
                format!(
                    "the {} unit of this SKU changed or is no longer sold since the change was \
                     proposed; reject it and propose the prices again",
                    l.unit_code
                ),
            ));
        }
    }
    // The costs the prices are checked against; a receipt posting waits for this approval.
    let mut averages: Vec<(SkuId, Decimal)> = Vec::new();
    for row in sqlx::query(
        "SELECT sku_id, average_cost::text AS average_cost FROM sku_costs
         WHERE organization_id = $1 AND sku_id = ANY($2) ORDER BY sku_id FOR SHARE",
    )
    .bind(org.as_uuid())
    .bind(&skus)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    {
        if let Some(a) = opt_decimal(&row, "average_cost")? {
            averages.push((SkuId::from_uuid(row.try_get("sku_id").map_err(db)?), a));
        }
    }
    let average_of = |sku: SkuId| averages.iter().find(|(s, _)| *s == sku).map(|(_, a)| *a);
    // A branch's own price is checked on its own cost where it keeps one (ADR 0014); a
    // receipt of a transfer waits for this approval.
    let mut own: Vec<(SkuId, Decimal)> = Vec::new();
    if let Some(branch) = change.branch_id {
        for row in sqlx::query(
            "SELECT sku_id, average_cost::text AS average_cost FROM branch_sku_costs
             WHERE organization_id = $1 AND branch_id = $2 AND sku_id = ANY($3)
             ORDER BY sku_id FOR SHARE",
        )
        .bind(org.as_uuid())
        .bind(branch.as_uuid())
        .bind(&skus)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        {
            if let Some(a) = opt_decimal(&row, "average_cost")? {
                own.push((SkuId::from_uuid(row.try_get("sku_id").map_err(db)?), a));
            }
        }
    }
    let own_of = |sku: SkuId| own.iter().find(|(s, _)| *s == sku).map(|(_, a)| *a);
    // A one-product request also records its cost on the request, as before.
    let average = change.sku_id.and_then(average_of);
    // A branch's own price earns on the branch cost; an organization price on the company's
    // cost, and both must meet the branch minimum (BD-44).
    let seller = if change.branch_id.is_some() {
        Seller::Branch
    } else {
        Seller::Organization
    };
    let checks: Vec<_> = change
        .lines
        .iter()
        .map(|l| {
            let costs = CostBasis::new(
                seller,
                pricing::unit_cost(average_of(l.sku_id), l.base_quantity),
                Some(&settings),
            )
            .with_branch_cost(
                seller,
                pricing::unit_cost(own_of(l.sku_id), l.base_quantity),
            );
            pricing::check(l.price, costs, Some(&settings))
        })
        .collect();
    let under: Vec<String> = change
        .lines
        .iter()
        .zip(&checks)
        .filter(|(_, c)| c.needs_override())
        .map(|(l, c)| match c.minimum_price {
            Some(m) => format!(
                "{} per {} at {} (minimum {m})",
                l.level, l.unit_code, l.price
            ),
            None => format!("{} per {} (no cost to check against)", l.level, l.unit_code),
        })
        .collect();
    if !under.is_empty() && !step.override_below_minimum {
        return Err(precondition(
            "BELOW_MINIMUM_MARKUP",
            format!(
                "under the minimum markup on cost: {}; approve with override_below_minimum and \
                 a comment, or reject",
                under.join("; ")
            ),
        ));
    }
    for (l, c) in change.lines.iter().zip(&checks) {
        sqlx::query(
            "UPDATE price_change_lines SET minimum_price = $4::numeric, below_minimum = $5,
                 average_cost = $6::numeric
             WHERE organization_id = $1 AND price_change_id = $2 AND line_no = $3",
        )
        .bind(org.as_uuid())
        .bind(change.id.as_uuid())
        .bind(l.line_no)
        .bind(c.minimum_price.map(|m| m.to_string()))
        .bind(c.below_minimum)
        .bind(average_of(l.sku_id).map(|a| a.to_string()))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    sqlx::query(
        "UPDATE price_changes SET status = 'approved', decided_by = $3, decided_at = now(),
             decision_comment = $4, settings_proposal_id = $5,
             average_cost_at_decision = $6::numeric, below_minimum_overridden = $7,
             version = version + 1
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(org.as_uuid())
    .bind(change.id.as_uuid())
    .bind(user.as_uuid())
    .bind(step.comment.as_deref())
    .bind(version.id.as_uuid())
    .bind(average.map(|a| a.to_string()))
    .bind(!under.is_empty())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    for l in &change.lines {
        sqlx::query(
            "INSERT INTO sku_prices (id, organization_id, price_list_id, sku_id, level, unit_code,
                 base_quantity, price, effective_from, price_change_id, line_no, approved_by,
                 approved_at)
             SELECT $3, c.organization_id, c.price_list_id, l.sku_id, l.level, l.unit_code,
                    l.base_quantity, l.price, c.effective_from, c.id, l.line_no, c.decided_by,
                    c.decided_at
             FROM price_changes c
             JOIN price_change_lines l ON l.price_change_id = c.id
             WHERE c.organization_id = $1 AND c.id = $2 AND l.line_no = $4",
        )
        .bind(org.as_uuid())
        .bind(change.id.as_uuid())
        .bind(SkuPriceId::new().as_uuid())
        .bind(l.line_no)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(json!({
        "settings_proposal_id": version.id,
        "branch_id": change.branch_id,
        "average_cost": average.map(|a| a.to_string()),
        "branch_costs": checks.iter().map(|c| c.branch_cost.map(|b| b.to_string())).collect::<Vec<_>>(),
        "below_minimum_overridden": !under.is_empty(),
        "under_minimum": under,
        "effective_from": change.effective_from.to_string(),
    }))
}

impl PriceStore for PgDirectory {
    async fn priced_sku(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> AppResult<Option<PricedSku>> {
        let Some(row) = sqlx::query(
            "SELECT k.id, k.status::text AS status, k.stock_code, k.display_label, k.base_unit,
                    k.product_id, p.display_label AS product_label
             FROM skus k JOIN products p ON p.id = k.product_id
             WHERE k.organization_id = $1 AND k.id = $2",
        )
        .bind(organization.as_uuid())
        .bind(sku.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        else {
            return Ok(None);
        };
        let status: String = row.try_get("status").map_err(db)?;
        let code: i64 = row.try_get("stock_code").map_err(db)?;
        Ok(Some(PricedSku {
            id: sku,
            status: stored(&status)?,
            stock_code: u64::try_from(code)
                .map_err(AppError::internal)
                .and_then(|n| StockCode::from_sequence(n).map_err(AppError::internal))?,
            display_label: row.try_get("display_label").map_err(db)?,
            base_unit: row.try_get("base_unit").map_err(db)?,
            product_id: ProductId::from_uuid(row.try_get("product_id").map_err(db)?),
            product_label: row.try_get("product_label").map_err(db)?,
        }))
    }

    async fn skus_by_stock_code(
        &self,
        organization: OrganizationId,
        codes: &[StockCode],
    ) -> AppResult<Vec<PricedSku>> {
        let codes: Vec<i64> = codes
            .iter()
            .map(|c| i64::try_from(c.sequence()).map_err(AppError::internal))
            .collect::<AppResult<_>>()?;
        sqlx::query(
            "SELECT k.id, k.status::text AS status, k.stock_code, k.display_label, k.base_unit,
                    k.product_id, p.display_label AS product_label
             FROM skus k JOIN products p ON p.id = k.product_id
             WHERE k.organization_id = $1 AND k.stock_code = ANY($2)
             ORDER BY k.stock_code",
        )
        .bind(organization.as_uuid())
        .bind(&codes)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|row| {
            let status: String = row.try_get("status").map_err(db)?;
            let code: i64 = row.try_get("stock_code").map_err(db)?;
            Ok(PricedSku {
                id: SkuId::from_uuid(row.try_get("id").map_err(db)?),
                status: stored(&status)?,
                stock_code: u64::try_from(code)
                    .map_err(AppError::internal)
                    .and_then(|n| StockCode::from_sequence(n).map_err(AppError::internal))?,
                display_label: row.try_get("display_label").map_err(db)?,
                base_unit: row.try_get("base_unit").map_err(db)?,
                product_id: ProductId::from_uuid(row.try_get("product_id").map_err(db)?),
                product_label: row.try_get("product_label").map_err(db)?,
            })
        })
        .collect()
    }

    async fn sale_units(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> AppResult<Vec<SaleUnit>> {
        sqlx::query(
            "SELECT u.id, u.unit_code, iu.name, (u.numerator / u.denominator)::bigint AS base
             FROM sku_uoms u
             JOIN inventory_units iu
               ON iu.organization_id = u.organization_id AND iu.code = u.unit_code
             WHERE u.organization_id = $1 AND u.sku_id = $2 AND u.status = 'approved'
               AND u.can_sell
             ORDER BY base, u.unit_code",
        )
        .bind(organization.as_uuid())
        .bind(sku.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|row| {
            Ok(SaleUnit {
                unit_code: row.try_get("unit_code").map_err(db)?,
                unit_name: row.try_get("name").map_err(db)?,
                sku_uom_id: SkuUomId::from_uuid(row.try_get("id").map_err(db)?),
                base_quantity: row.try_get("base").map_err(db)?,
            })
        })
        .collect()
    }

    async fn local_date(
        &self,
        organization: OrganizationId,
        branch: Option<BranchId>,
    ) -> AppResult<Date> {
        sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT (now() AT TIME ZONE COALESCE(
                 (SELECT timezone FROM branches WHERE organization_id = $1 AND id = $2),
                 {HOME_ZONE}))::date"
        )))
        .bind(organization.as_uuid())
        .bind(branch.map(|b| b.as_uuid()))
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    async fn latest_local_date(&self, organization: OrganizationId) -> AppResult<Date> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        latest_local_date_in(&mut conn, organization).await
    }

    async fn prices(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        day: Date,
        branch: Option<BranchId>,
    ) -> AppResult<(Vec<SkuPrice>, Vec<SkuPrice>)> {
        // The branch's own price wins over the organization's, whatever their dates.
        let now = sqlx::query(AssertSqlSafe(format!(
            "SELECT * FROM (
                 SELECT DISTINCT ON (x.level, x.unit_code) x.* FROM ({PRICE_SELECT}
                     WHERE p.organization_id = $1 AND p.sku_id = $2 AND p.effective_from <= $3
                       AND {LISTS_AT}
                 ) x
                 ORDER BY x.level, x.unit_code, (x.branch_id IS NOT NULL) DESC,
                          x.effective_from DESC, x.approved_at DESC, x.id DESC
             ) y ORDER BY array_position(ARRAY['wholesale', 'retail'], level), base_quantity,
                      unit_code"
        )))
        .bind(organization.as_uuid())
        .bind(sku.as_uuid())
        .bind(day)
        .bind(branch.map(|b| b.as_uuid()))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(price_row)
        .collect::<AppResult<Vec<_>>>()?;
        let later = sqlx::query(AssertSqlSafe(format!(
            "SELECT * FROM (
                 SELECT DISTINCT ON (x.branch_id, x.effective_from, x.level, x.unit_code) x.*
                 FROM ({PRICE_SELECT}
                     WHERE p.organization_id = $1 AND p.sku_id = $2 AND p.effective_from > $3
                       AND {LISTS_AT}
                 ) x
                 ORDER BY x.branch_id, x.effective_from, x.level, x.unit_code,
                          x.approved_at DESC, x.id DESC
             ) y ORDER BY effective_from, array_position(ARRAY['wholesale', 'retail'], level),
                      base_quantity, unit_code, (branch_id IS NOT NULL) DESC"
        )))
        .bind(organization.as_uuid())
        .bind(sku.as_uuid())
        .bind(day)
        .bind(branch.map(|b| b.as_uuid()))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(price_row)
        .collect::<AppResult<Vec<_>>>()?;
        Ok((now, later))
    }

    async fn listed_prices(
        &self,
        organization: OrganizationId,
        level: PriceLevel,
        day: Date,
    ) -> AppResult<Vec<ListedPrice>> {
        sqlx::query(
            "SELECT DISTINCT ON (k.stock_code, p.price_list_id, p.unit_code)
                    p.sku_id, k.product_id, k.stock_code, k.display_label AS sku_label,
                    d.display_label AS product_label, sc.average_cost::text AS average_cost,
                    l.branch_id, p.unit_code, p.base_quantity, p.price::text AS price,
                    p.effective_from, c.number AS change_number
             FROM sku_prices p
             JOIN price_lists l ON l.id = p.price_list_id
             JOIN price_changes c ON c.id = p.price_change_id
             JOIN skus k ON k.organization_id = p.organization_id AND k.id = p.sku_id
             JOIN products d ON d.id = k.product_id
             LEFT JOIN sku_costs sc ON sc.organization_id = p.organization_id
                                   AND sc.sku_id = p.sku_id
             WHERE p.organization_id = $1 AND p.level = $2::price_level
               AND p.effective_from <= $3 AND k.status = 'approved'
             ORDER BY k.stock_code, p.price_list_id, p.unit_code, p.effective_from DESC,
                      p.approved_at DESC, p.id DESC",
        )
        .bind(organization.as_uuid())
        .bind(level.as_str())
        .bind(day)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|row| {
            let code: i64 = row.try_get("stock_code").map_err(db)?;
            let price: String = row.try_get("price").map_err(db)?;
            let branch: Option<Uuid> = row.try_get("branch_id").map_err(db)?;
            Ok(ListedPrice {
                sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
                product_id: ProductId::from_uuid(row.try_get("product_id").map_err(db)?),
                stock_code: u64::try_from(code)
                    .map_err(AppError::internal)
                    .and_then(|n| StockCode::from_sequence(n).map_err(AppError::internal))?,
                sku_label: row.try_get("sku_label").map_err(db)?,
                product_label: row.try_get("product_label").map_err(db)?,
                average_cost: opt_decimal(row, "average_cost")?,
                branch_id: branch.map(BranchId::from_uuid),
                unit_code: row.try_get("unit_code").map_err(db)?,
                base_quantity: row.try_get("base_quantity").map_err(db)?,
                price: decimal(&price)?,
                effective_from: row.try_get("effective_from").map_err(db)?,
                price_change_number: row.try_get("change_number").map_err(db)?,
            })
        })
        .collect()
    }

    #[allow(clippy::too_many_arguments)]
    async fn price_history(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        branch: Option<BranchId>,
        level: Option<PriceLevel>,
        unit_code: Option<&str>,
        before: Option<SkuPriceId>,
        limit: u32,
    ) -> AppResult<SkuPricePage> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "{PRICE_SELECT}
             WHERE p.organization_id = $1 AND p.sku_id = $2
               AND ($3::text IS NULL OR p.level::text = $3)
               AND ($4::text IS NULL OR p.unit_code = $4)
               AND ($5::uuid IS NULL OR (p.effective_from, p.approved_at, p.id) <
                    (SELECT effective_from, approved_at, id FROM sku_prices
                     WHERE organization_id = $1 AND id = $5))
               AND (($7::uuid IS NULL AND l.kind = 'organization') OR l.branch_id = $7)
             ORDER BY p.effective_from DESC, p.approved_at DESC, p.id DESC
             LIMIT $6"
        )))
        .bind(organization.as_uuid())
        .bind(sku.as_uuid())
        .bind(level.map(PriceLevel::as_str))
        .bind(unit_code)
        .bind(before.map(|b| b.as_uuid()))
        .bind(i64::from(limit) + 1)
        .bind(branch.map(|b| b.as_uuid()))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows.iter().map(price_row).collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let next_before = if more {
            items.last().map(|p| p.id)
        } else {
            None
        };
        Ok(SkuPricePage { items, next_before })
    }

    async fn create_change(
        &self,
        meta: &CommandMeta,
        new: &NewPriceChange,
    ) -> AppResult<PriceChange> {
        const SCOPE: &str = "pricing.price_change.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(c) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(c);
        }
        // The organization's list, or the branch's own, made on first use.
        let list: Uuid = match new.branch {
            None => {
                sqlx::query(
                    "INSERT INTO price_lists (id, organization_id, kind, name)
                     VALUES ($1, $2, 'organization', 'Organization price list')
                     ON CONFLICT (organization_id) WHERE kind = 'organization' DO NOTHING",
                )
                .bind(PriceListId::new().as_uuid())
                .bind(org.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                sqlx::query_scalar(
                    "SELECT id FROM price_lists
                     WHERE organization_id = $1 AND kind = 'organization'",
                )
                .bind(org.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?
            }
            Some(branch) => {
                sqlx::query(
                    "INSERT INTO price_lists (id, organization_id, kind, branch_id, name)
                     SELECT $1, $2, 'branch', b.id, b.code || ' price list'
                     FROM branches b WHERE b.organization_id = $2 AND b.id = $3
                     ON CONFLICT (organization_id, branch_id) WHERE kind = 'branch' DO NOTHING",
                )
                .bind(PriceListId::new().as_uuid())
                .bind(org.as_uuid())
                .bind(branch.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                sqlx::query_scalar(
                    "SELECT id FROM price_lists
                     WHERE organization_id = $1 AND kind = 'branch' AND branch_id = $2",
                )
                .bind(org.as_uuid())
                .bind(branch.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or(AppError::NotFound("branch"))?
            }
        };
        let number: i32 = sqlx::query_scalar(
            "INSERT INTO price_change_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = price_change_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = PriceChangeId::new();
        sqlx::query(
            "INSERT INTO price_changes (id, organization_id, number, price_list_id, sku_id,
                 effective_from, reason, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(number)
        .bind(list)
        .bind(new.sku.map(|s| s.as_uuid()))
        .bind(new.effective_from)
        .bind(&new.reason)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        insert_lines(&mut tx, org, id, &new.lines).await?;
        let c = load(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("price change vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "pricing.price_change.created",
                object_type: OBJECT,
                object_id: Some(id.as_uuid()),
                reason: Some(&c.reason),
                changes: json!({
                    "number": c.number, "sku_id": c.sku_id, "branch_id": c.branch_id,
                    "effective_from": c.effective_from.to_string(),
                    "lines": lines_audit(&c.lines),
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &c).await?;
        tx.commit().await.map_err(db)?;
        Ok(c)
    }

    async fn update_change(
        &self,
        meta: &CommandMeta,
        id: PriceChangeId,
        expected_version: i32,
        edit: &PriceChangeEdit,
    ) -> AppResult<PriceChange> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before = load(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("price change"))?;
        check_version(before.version, expected_version)?;
        if before.status != ProposalStatus::Draft {
            return Err(AppError::InvalidState(format!(
                "price change {} is {}; only a draft is edited",
                before.number, before.status
            )));
        }
        sqlx::query(
            "UPDATE price_changes SET effective_from = COALESCE($3, effective_from),
                 reason = COALESCE($4, reason), updated_by = $5, updated_at = now(),
                 version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(edit.effective_from)
        .bind(edit.reason.as_deref())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        if let Some(lines) = &edit.lines {
            sqlx::query(
                "DELETE FROM price_change_lines WHERE organization_id = $1 AND price_change_id = $2",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            insert_lines(&mut tx, org, id, lines).await?;
        }
        let after = load(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("price change vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "pricing.price_change.updated",
                object_type: OBJECT,
                object_id: Some(id.as_uuid()),
                reason: Some(&after.reason),
                changes: json!({
                    "number": after.number,
                    "before": {"effective_from": before.effective_from.to_string(),
                               "reason": before.reason, "lines": lines_audit(&before.lines)},
                    "after": {"effective_from": after.effective_from.to_string(),
                              "reason": after.reason, "lines": lines_audit(&after.lines)},
                    "version": after.version,
                }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn step_change(
        &self,
        meta: &CommandMeta,
        id: PriceChangeId,
        expected_version: i32,
        step: &PriceChangeStep,
    ) -> AppResult<PriceChange> {
        let scope = format!("pricing.price_change.{}", step.action);
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(c) = claim(&mut tx, meta, &scope).await? {
            return Ok(c);
        }
        let before = load(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("price change"))?;
        check_version(before.version, expected_version)?;
        let next = step.action.next(before.status).ok_or_else(|| {
            AppError::InvalidState(format!(
                "price change {} is {}; it cannot be {}",
                before.number,
                before.status,
                past(step.action)
            ))
        })?;
        // Four eyes (BD-42, ADR 0009): no maker decides their own change.
        if step.action.is_decision() && makers(&mut tx, org, &before).await?.contains(&user) {
            return Err(AppError::SelfApproval);
        }
        let mut changes = json!({"number": before.number, "from": before.status, "to": next});
        match step.action {
            ProposalAction::Approve => {
                changes["approval"] = approve(&mut tx, meta, user, &before, step).await?;
            }
            ProposalAction::Submit => {
                sqlx::query(
                    "UPDATE price_changes SET status = 'submitted', submitted_by = $3,
                         submitted_at = now(), version = version + 1
                     WHERE organization_id = $1 AND id = $2",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(user.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
            ProposalAction::Reject | ProposalAction::Withdraw => {
                sqlx::query(
                    "UPDATE price_changes SET status = $3::price_change_status, decided_by = $4,
                         decided_at = now(), decision_comment = $5, version = version + 1
                     WHERE organization_id = $1 AND id = $2",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(next.as_str())
                .bind(user.as_uuid())
                .bind(step.comment.as_deref())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
        }
        let after = load(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("price change vanished"))?;
        if step.action == ProposalAction::Approve {
            changes["lines"] = lines_audit(&after.lines);
        }
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: &format!("pricing.price_change.{}", past(step.action)),
                object_type: OBJECT,
                object_id: Some(id.as_uuid()),
                reason: step.comment.as_deref(),
                changes,
            },
        )
        .await?;
        complete(&mut tx, meta, &scope, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn get_change(
        &self,
        organization: OrganizationId,
        id: PriceChangeId,
    ) -> AppResult<Option<PriceChange>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id, false).await
    }

    async fn list_changes(
        &self,
        organization: OrganizationId,
        filter: &PriceChangeFilter,
        before: Option<PriceChangeId>,
        limit: u32,
    ) -> AppResult<PriceChangePage> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM price_changes
             WHERE organization_id = $1
               AND ($2::text IS NULL OR status::text = $2)
               AND ($3::uuid IS NULL OR sku_id = $3 OR EXISTS (
                        SELECT 1 FROM price_change_lines l
                        WHERE l.organization_id = $1 AND l.price_change_id = price_changes.id
                          AND l.sku_id = $3))
               AND ($4::uuid IS NULL OR number < (SELECT number FROM price_changes
                                                  WHERE organization_id = $1 AND id = $4))
               AND ($6::uuid IS NULL OR price_list_id IN (
                        SELECT id FROM price_lists
                        WHERE organization_id = $1 AND branch_id = $6))
             ORDER BY number DESC LIMIT $5",
        )
        .bind(organization.as_uuid())
        .bind(filter.status.map(|s| s.as_str()))
        .bind(filter.sku.map(|s| s.as_uuid()))
        .bind(before.map(|b| b.as_uuid()))
        .bind(i64::from(limit) + 1)
        .bind(filter.branch.map(|b| b.as_uuid()))
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let more = ids.len() > limit as usize;
        let mut items = Vec::with_capacity(ids.len());
        for id in ids.into_iter().take(limit as usize) {
            if let Some(c) =
                load(&mut conn, organization, PriceChangeId::from_uuid(id), false).await?
            {
                items.push(c);
            }
        }
        let next_before = if more {
            items.last().map(|c| c.id)
        } else {
            None
        };
        Ok(PriceChangePage { items, next_before })
    }
}
