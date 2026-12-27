//! Sales invoices in Postgres (plan `finance` phase 7.2): drafts from deliveries, issue with
//! the ledger entry in the same transaction, cancel a draft.
//!
//! Lock order, always the same so two commands never wait on each other in a circle:
//! 1. the idempotency record (`claim`);
//! 2. generation only: the organization's invoicing advisory lock, so concurrent generation
//!    queues and each delivery is drafted once (the unique live-line index backs it up);
//! 3. issue and cancel: the invoice row, `FOR UPDATE`;
//! 4. issue only: the `INV` number counter, then the ledger's own locks inside `post_in`
//!    (the period `FOR SHARE`, the entry number counter).
//!
//! Generation takes no invoice row locks and issue takes no advisory lock, so neither waits
//! for the other; reversal (a ledger entry) updates the invoice through a trigger after the
//! original's lock in `reverse_in`, and an invoice is reversed only once it is issued.

use std::collections::{BTreeMap, BTreeSet};

use medina_application::context::CommandMeta;
use medina_application::context::{Page, Paged};
use medina_application::invoicing::invoice_refused;
use medina_application::ports::invoicing::{
    Etims, InvoiceFilter, InvoiceRecipient, InvoiceStore, InvoiceSummary, ReadyDelivery,
    ReadyFilter, SalesInvoice, SalesInvoiceLine,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::{EntryDraft, document_code};
use medina_domain::finance::invoice::{
    InvoiceStatus, InvoiceTiming, InvoicingSettings, LineIn, Rounding, due_date, price, tax_on,
};
use medina_domain::finance::settings::{TaxKind, TaxSettings};
use medina_domain::finance::vat_class::code_for_class;
use medina_domain::sales::customers::PaymentTerms;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, OrganizationId, SalesInvoiceId, SalesOrderId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::finance::{parse_money, post_in, refused, user};
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db,
};

fn invoice_db(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, c)) if c == "sales_invoice_lines_delivery_once" => AppError::Duplicate {
            code: "DELIVERY_ALREADY_INVOICED",
            message: "a delivery is already on a live invoice".into(),
        },
        Some((_, c)) if c == "sales_invoices_fixed" || c == "sales_invoice_lines_fixed" => {
            AppError::InvalidState("the invoice can't change in its current status".into())
        }
        _ => refused(e, "invoice, delivery or account"),
    }
}

fn decimal(text: &str) -> AppResult<Decimal> {
    Decimal::from_str_exact(text).map_err(AppError::internal)
}

fn parse<T: std::str::FromStr>(text: &str, what: &str) -> AppResult<T> {
    text.parse::<T>()
        .map_err(|_| AppError::internal(format!("unknown {what} {text}")))
}

const SELECT: &str =
    "SELECT i.id, i.status, i.year, i.number, i.order_id, o.number AS order_number,
        i.stop_id, i.customer_id, i.customer_code, i.customer_name, i.customer_kra_pin,
        i.document_style::text AS style, i.site_id, b.name AS site_name, i.invoice_date,
        i.due_date, i.rounding, i.net::text AS net_text, i.vat::text AS vat_text,
        i.gross::text AS gross_text, i.entry_id, e.year AS entry_year, e.number AS entry_number,
        (SELECT oi.balance_due::text FROM finance_lines fl
         JOIN finance_open_items oi ON oi.line_id = fl.id
         WHERE fl.entry_id = i.entry_id AND fl.customer_id = i.customer_id
           AND oi.side = 'debit'
         ORDER BY fl.line_no LIMIT 1) AS balance_text,
        i.etims_invoice_no, i.etims_cu_serial, i.etims_qr, i.etims_signed_at,
        i.created_by, i.created_at, i.issued_at, i.cancel_reason, i.version
    FROM sales_invoices i
    JOIN sales_orders o ON o.id = i.order_id
    JOIN branches b ON b.id = i.site_id
    LEFT JOIN finance_entries e ON e.id = i.entry_id";

fn invoice_row(r: &PgRow, lines: Vec<SalesInvoiceLine>) -> AppResult<SalesInvoice> {
    let status: String = r.try_get("status").map_err(db)?;
    let rounding: String = r.try_get("rounding").map_err(db)?;
    let year: Option<i16> = r.try_get("year").map_err(db)?;
    let number: Option<i64> = r.try_get("number").map_err(db)?;
    let style: String = r.try_get("style").map_err(db)?;
    let entry_year: Option<i16> = r.try_get("entry_year").map_err(db)?;
    let entry_number: Option<i64> = r.try_get("entry_number").map_err(db)?;
    let balance: Option<String> = r.try_get("balance_text").map_err(db)?;
    let money = |c: &str| -> AppResult<_> { parse_money(&r.try_get::<String, _>(c).map_err(db)?) };
    Ok(SalesInvoice {
        id: SalesInvoiceId::from_uuid(r.try_get("id").map_err(db)?),
        status: parse(&status, "invoice status")?,
        code: year
            .zip(number)
            .map(|(y, n)| document_code("INV", i32::from(y), n)),
        order_id: SalesOrderId::from_uuid(r.try_get("order_id").map_err(db)?),
        order_number: r.try_get("order_number").map_err(db)?,
        stop_id: r.try_get("stop_id").map_err(db)?,
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        customer_code: r.try_get("customer_code").map_err(db)?,
        customer_name: r.try_get("customer_name").map_err(db)?,
        customer_kra_pin: r.try_get("customer_kra_pin").map_err(db)?,
        document_style: parse(&style, "document style")?,
        site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
        site_name: r.try_get("site_name").map_err(db)?,
        invoice_date: r.try_get("invoice_date").map_err(db)?,
        due_date: r.try_get("due_date").map_err(db)?,
        rounding: parse::<Rounding>(&rounding, "rounding")?,
        net: money("net_text")?,
        vat: money("vat_text")?,
        gross: money("gross_text")?,
        entry_id: r
            .try_get::<Option<Uuid>, _>("entry_id")
            .map_err(db)?
            .map(FinanceEntryId::from_uuid),
        entry_code: entry_year
            .zip(entry_number)
            .map(|(y, n)| document_code("JE", i32::from(y), n)),
        balance_due: balance.map(|b| parse_money(&b)).transpose()?,
        etims: Etims {
            invoice_no: r.try_get("etims_invoice_no").map_err(db)?,
            cu_serial: r.try_get("etims_cu_serial").map_err(db)?,
            qr: r.try_get("etims_qr").map_err(db)?,
            signed_at: r.try_get("etims_signed_at").map_err(db)?,
        },
        created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
        created_at: r.try_get("created_at").map_err(db)?,
        issued_at: r.try_get("issued_at").map_err(db)?,
        cancel_reason: r.try_get("cancel_reason").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
        lines,
    })
}

async fn lines_of(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<SalesInvoiceLine>> {
    let rows = sqlx::query(
        "SELECT l.line_no, l.delivery_id, l.order_line_no, l.sku_id, l.product_id,
                p.display_label AS product_name, l.unit_code, l.quantity,
                l.unit_price::text AS price_text, l.tax_code, l.tax_kind,
                l.tax_rate::text AS rate_text, l.net::text AS net_text, l.vat::text AS vat_text,
                l.gross::text AS gross_text, l.released_at
         FROM sales_invoice_lines l JOIN products p ON p.id = l.product_id
         WHERE l.invoice_id = $1 ORDER BY l.line_no",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let text = |c: &str| r.try_get::<String, _>(c).map_err(db);
            let kind = text("tax_kind")?;
            Ok(SalesInvoiceLine {
                line_no: r.try_get("line_no").map_err(db)?,
                delivery_id: r.try_get("delivery_id").map_err(db)?,
                order_line_no: r.try_get("order_line_no").map_err(db)?,
                sku_id: r.try_get("sku_id").map_err(db)?,
                product_id: r.try_get("product_id").map_err(db)?,
                product_name: text("product_name")?,
                unit_code: text("unit_code")?,
                quantity: r.try_get("quantity").map_err(db)?,
                unit_price: decimal(&text("price_text")?)?,
                tax_code: text("tax_code")?,
                tax_kind: parse::<TaxKind>(&kind, "tax kind")?,
                tax_rate: r
                    .try_get::<Option<String>, _>("rate_text")
                    .map_err(db)?
                    .map(|t| decimal(&t))
                    .transpose()?,
                net: parse_money(&text("net_text")?)?,
                vat: parse_money(&text("vat_text")?)?,
                gross: parse_money(&text("gross_text")?)?,
                released_at: r.try_get("released_at").map_err(db)?,
            })
        })
        .collect()
}

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesInvoiceId,
) -> AppResult<Option<SalesInvoice>> {
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE i.organization_id = $1 AND i.id = $2"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let lines = lines_of(conn, id.as_uuid()).await?;
    invoice_row(&row, lines).map(Some)
}

async fn must_load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesInvoiceId,
) -> AppResult<SalesInvoice> {
    load(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("invoice"))
}

/// The invoice's status and version, locked for the rest of the transaction.
async fn lock(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesInvoiceId,
    expected_version: i32,
) -> AppResult<(InvoiceStatus, Uuid, Date)> {
    let row = sqlx::query(
        "SELECT status, version, customer_id, invoice_date FROM sales_invoices
         WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("invoice"))?;
    check_version(row.try_get("version").map_err(db)?, expected_version)?;
    let status: String = row.try_get("status").map_err(db)?;
    Ok((
        parse(&status, "invoice status")?,
        row.try_get("customer_id").map_err(db)?,
        row.try_get("invoice_date").map_err(db)?,
    ))
}

fn wrong_status(status: InvoiceStatus, step: &str) -> AppError {
    AppError::InvalidState(format!(
        "a {status} invoice can't be {step}; only a draft can"
    ))
}

async fn audit_invoice(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &'static str,
    id: Uuid,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "sales_invoice",
            object_id: Some(id),
            reason,
            changes,
        },
    )
    .await
}

/// What deliveries share an invoice: the order, and per delivery its stop and day.
type GroupKey = (Uuid, Option<Uuid>, Option<Date>);

/// One delivery not on a live invoice line.
struct Candidate {
    delivery: Uuid,
    order: Uuid,
    line_no: i32,
    quantity: i64,
    delivered_on: Date,
    stop: Option<Uuid>,
    sku: Uuid,
    product: Uuid,
    unit_code: String,
    unit_price: Decimal,
    customer: Uuid,
    site: Uuid,
}

struct Customer {
    code: String,
    name: String,
    kra_pin: Option<String>,
    terms: PaymentTerms,
    style: String,
}

async fn candidates(
    conn: &mut PgConnection,
    org: OrganizationId,
    timing: InvoiceTiming,
) -> AppResult<Vec<Candidate>> {
    let rows = sqlx::query(
        "SELECT d.id, d.order_id, d.line_no, d.quantity, d.delivered_on, d.stop_id, l.sku_id,
                s.product_id, l.unit_code, l.unit_price::text AS price_text, o.customer_id,
                o.site_id
         FROM sales_deliveries d
         JOIN sales_orders o ON o.id = d.order_id
         JOIN sales_order_lines l ON l.order_id = d.order_id AND l.line_no = d.line_no
         JOIN skus s ON s.id = l.sku_id
         WHERE d.organization_id = $1 AND l.unit_price IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM sales_invoice_lines il
                           WHERE il.delivery_id = d.id AND il.released_at IS NULL)
           AND NOT sales_delivery_billed_before($1, o.customer_id, d.delivered_on)
           AND ($2 = 'per_delivery' OR sales_order_complete(o.id))
         ORDER BY o.id, d.delivered_on, d.stop_id NULLS FIRST, d.line_no, d.id",
    )
    .bind(org.as_uuid())
    .bind(timing.as_str())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            Ok(Candidate {
                delivery: r.try_get("id").map_err(db)?,
                order: r.try_get("order_id").map_err(db)?,
                line_no: r.try_get("line_no").map_err(db)?,
                quantity: r.try_get("quantity").map_err(db)?,
                delivered_on: r.try_get("delivered_on").map_err(db)?,
                stop: r.try_get("stop_id").map_err(db)?,
                sku: r.try_get("sku_id").map_err(db)?,
                product: r.try_get("product_id").map_err(db)?,
                unit_code: r.try_get("unit_code").map_err(db)?,
                unit_price: decimal(&r.try_get::<String, _>("price_text").map_err(db)?)?,
                customer: r.try_get("customer_id").map_err(db)?,
                site: r.try_get("site_id").map_err(db)?,
            })
        })
        .collect()
}

async fn customers(
    conn: &mut PgConnection,
    org: OrganizationId,
    ids: &[Uuid],
) -> AppResult<BTreeMap<Uuid, Customer>> {
    let rows = sqlx::query(
        "SELECT id, code, name, kra_pin, payment_terms::text AS terms,
                document_style::text AS style
         FROM customers WHERE organization_id = $1 AND id = ANY($2)",
    )
    .bind(org.as_uuid())
    .bind(ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let terms: String = r.try_get("terms").map_err(db)?;
            Ok((
                r.try_get("id").map_err(db)?,
                Customer {
                    code: r.try_get("code").map_err(db)?,
                    name: r.try_get("name").map_err(db)?,
                    kra_pin: r.try_get("kra_pin").map_err(db)?,
                    terms: parse(&terms, "payment terms")?,
                    style: r.try_get("style").map_err(db)?,
                },
            ))
        })
        .collect()
}

/// Drafts one invoice from a group of deliveries of one order.
async fn draft(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    creator: UserId,
    group: &[&Candidate],
    customer: &Customer,
    invoicing: &InvoicingSettings,
    tax: &TaxSettings,
) -> AppResult<SalesInvoiceId> {
    let first = group[0];
    let invoice_date = group
        .iter()
        .map(|c| c.delivered_on)
        .max()
        .unwrap_or(first.delivered_on);
    // An approved VAT class decides each line's code (plan `finance-revision` 10B); without
    // one, the invoicing settings do, unless classes are required.
    let products: Vec<Uuid> = group.iter().map(|c| c.product).collect();
    let org = meta.organization_id;
    super::vat_classes::require_classified(&mut *conn, org, &products, invoice_date).await?;
    let classes = super::vat_classes::classes_on(&mut *conn, org, &products, invoice_date).await?;
    let mut taxed = Vec::with_capacity(group.len());
    for c in group {
        let code = match classes.get(&c.product) {
            Some(class) => {
                code_for_class(tax, *class, invoice_date).ok_or_else(|| AppError::Precondition {
                    code: "INVOICE_TAX",
                    message: format!(
                        "the tax settings have no {} code in force on {invoice_date}",
                        class.label()
                    ),
                })?
            }
            None => invoicing.code_for(c.product),
        };
        taxed.push(LineIn {
            quantity: c.quantity,
            unit_price: c.unit_price,
            tax: tax_on(tax, code, invoice_date).map_err(invoice_refused)?,
        });
    }
    let priced = price(&taxed, invoicing.rounding).map_err(invoice_refused)?;
    let id = SalesInvoiceId::new();
    // A stop is named only when every delivery on the invoice came from it.
    let stop = first
        .stop
        .filter(|s| group.iter().all(|c| c.stop == Some(*s)));
    sqlx::query(
        "INSERT INTO sales_invoices (id, organization_id, order_id, stop_id, customer_id,
             site_id, customer_code, customer_name, customer_kra_pin, document_style,
             invoice_date, due_date, rounding, net, vat, gross, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::customer_document_style, $11, $12,
                 $13, $14::numeric, $15::numeric, $16::numeric, $17)",
    )
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(first.order)
    .bind(stop)
    .bind(first.customer)
    .bind(first.site)
    .bind(&customer.code)
    .bind(&customer.name)
    .bind(&customer.kra_pin)
    .bind(&customer.style)
    .bind(invoice_date)
    .bind(due_date(customer.terms, invoice_date))
    .bind(invoicing.rounding.as_str())
    .bind(priced.net.to_string())
    .bind(priced.vat.to_string())
    .bind(priced.gross.to_string())
    .bind(creator.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(invoice_db)?;
    for (i, (c, (t, out))) in group
        .iter()
        .zip(taxed.iter().zip(&priced.lines))
        .enumerate()
    {
        sqlx::query(
            "INSERT INTO sales_invoice_lines (invoice_id, organization_id, line_no, delivery_id,
                 order_id, order_line_no, sku_id, product_id, unit_code, quantity, unit_price,
                 tax_code, tax_kind, tax_rate, net, vat, gross)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11::numeric, $12, $13,
                     $14::numeric, $15::numeric, $16::numeric, $17::numeric)",
        )
        .bind(id.as_uuid())
        .bind(meta.organization_id.as_uuid())
        .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
        .bind(c.delivery)
        .bind(c.order)
        .bind(c.line_no)
        .bind(c.sku)
        .bind(c.product)
        .bind(&c.unit_code)
        .bind(c.quantity)
        .bind(c.unit_price.to_string())
        .bind(&t.tax.code)
        .bind(t.tax.kind.as_str())
        .bind(t.tax.rate.map(|r| r.to_string()))
        .bind(out.net.to_string())
        .bind(out.vat.to_string())
        .bind(out.gross.to_string())
        .execute(&mut *conn)
        .await
        .map_err(invoice_db)?;
    }
    audit_invoice(
        conn,
        meta,
        "finance.sales_invoice_drafted",
        id.as_uuid(),
        None,
        json!({"order_id": first.order, "lines": group.len(), "net": priced.net.to_string(),
               "vat": priced.vat.to_string(), "gross": priced.gross.to_string()}),
    )
    .await?;
    Ok(id)
}

impl InvoiceStore for PgDirectory {
    async fn generate_drafts(
        &self,
        meta: &CommandMeta,
        invoicing: &InvoicingSettings,
        tax: &TaxSettings,
    ) -> AppResult<Vec<SalesInvoiceId>> {
        const SCOPE: &str = "finance.sales_invoice.generate";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let made = match claim::<Vec<SalesInvoiceId>>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(ids) => ids,
            Claim::Fresh => {
                let creator = user(meta)?;
                // Lock 2: one generation at a time per organization.
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                    .bind(format!("sales_invoices.generate:{}", org.as_uuid()))
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                let found = candidates(&mut tx, org, invoicing.timing).await?;
                let ids: Vec<Uuid> = found
                    .iter()
                    .map(|c| c.customer)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let people = customers(&mut tx, org, &ids).await?;
                // Per delivery: one hand-over or stop of one order, on one day. Per order
                // complete: the whole order.
                let mut groups: BTreeMap<GroupKey, Vec<&Candidate>> = BTreeMap::new();
                for c in &found {
                    let key = match invoicing.timing {
                        InvoiceTiming::PerDelivery => (c.order, c.stop, Some(c.delivered_on)),
                        InvoiceTiming::PerOrderComplete => (c.order, None, None),
                    };
                    groups.entry(key).or_default().push(c);
                }
                let mut made = Vec::with_capacity(groups.len());
                for group in groups.values() {
                    let customer = people
                        .get(&group[0].customer)
                        .ok_or_else(|| AppError::internal("order without its customer"))?;
                    made.push(
                        draft(&mut tx, meta, creator, group, customer, invoicing, tax).await?,
                    );
                }
                complete(&mut tx, meta, SCOPE, &made).await?;
                made
            }
        };
        tx.commit().await.map_err(invoice_db)?;
        Ok(made)
    }

    async fn issue_invoice(
        &self,
        meta: &CommandMeta,
        id: SalesInvoiceId,
        expected_version: i32,
        entry: Option<&EntryDraft>,
    ) -> AppResult<SalesInvoice> {
        const SCOPE: &str = "finance.sales_invoice.issue";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<SalesInvoiceId>(&mut tx, meta, SCOPE).await? {
            let issuer = user(meta)?;
            let (status, customer, invoice_date) = lock(&mut tx, org, id, expected_version).await?;
            if status != InvoiceStatus::Draft {
                return Err(wrong_status(status, "issued"));
            }
            let entry = entry.ok_or_else(|| wrong_status(status, "issued"))?;
            // Q4: a customer known only by an uploaded balance waits for its opening invoices,
            // so the ledger never starts from a part of what they owe.
            let held: bool = sqlx::query_scalar(
                "SELECT COALESCE((SELECT b.balance <> 0 FROM customer_balances b
                                  WHERE b.organization_id = $1 AND b.customer_id = $2
                                  ORDER BY b.as_of DESC, b.id DESC LIMIT 1), false)
                    AND NOT EXISTS (SELECT 1 FROM opening_invoices oi
                                    WHERE oi.organization_id = $1 AND oi.customer_id = $2)
                    AND NOT EXISTS (SELECT 1 FROM sales_invoices si
                                    WHERE si.organization_id = $1 AND si.customer_id = $2
                                      AND si.status IN ('issued', 'reversed'))",
            )
            .bind(org.as_uuid())
            .bind(customer)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            if held {
                return Err(AppError::Precondition {
                    code: "OPENING_INVOICES_REQUIRED",
                    message: "the customer's balance was uploaded but their opening invoices \
                              are not imported yet: import them before the first invoice"
                        .into(),
                });
            }
            let year = invoice_date.year();
            let number: i64 = sqlx::query_scalar("SELECT next_finance_number($1, 'INV', $2)")
                .bind(org.as_uuid())
                .bind(year)
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
            let code = document_code("INV", year, number);
            let mut posted = entry.clone();
            posted.description = Some(match &entry.description {
                Some(d) => format!("{code}: {d}"),
                None => code.clone(),
            });
            let entry_id = post_in(&mut tx, meta, &posted, None).await?;
            sqlx::query(
                "UPDATE sales_invoices
                 SET status = 'issued', year = $2, number = $3, entry_id = $4, issued_by = $5,
                     issued_at = now(), version = version + 1
                 WHERE id = $1",
            )
            .bind(id.as_uuid())
            .bind(i16::try_from(year).map_err(AppError::internal)?)
            .bind(number)
            .bind(entry_id.as_uuid())
            .bind(issuer.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(invoice_db)?;
            // Finance F3 (4.2.4): the order's balance holds go onto it in this transaction.
            super::balance_holds::apply_on_issue(&mut tx, meta, id).await?;
            audit_invoice(
                &mut tx,
                meta,
                "finance.sales_invoice_issued",
                id.as_uuid(),
                None,
                json!({"code": code, "entry_id": entry_id.as_uuid()}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(invoice_db)?;
        Ok(saved)
    }

    async fn cancel_draft(
        &self,
        meta: &CommandMeta,
        id: SalesInvoiceId,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<SalesInvoice> {
        const SCOPE: &str = "finance.sales_invoice.cancel";
        let org = meta.organization_id;
        let actor = user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(()) = claim::<()>(&mut tx, meta, SCOPE).await? {
            let saved = must_load(&mut tx, org, id).await?;
            tx.commit().await.map_err(db)?;
            return Ok(saved);
        }
        let (status, _, _) = lock(&mut tx, org, id, expected_version).await?;
        if status != InvoiceStatus::Draft {
            return Err(wrong_status(status, "cancelled"));
        }
        sqlx::query(
            "UPDATE sales_invoice_lines SET released_at = now()
             WHERE invoice_id = $1 AND released_at IS NULL",
        )
        .bind(id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(invoice_db)?;
        sqlx::query(
            "UPDATE sales_invoices
             SET status = 'cancelled', cancelled_by = $2, cancelled_at = now(),
                 cancel_reason = $3, version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(actor.as_uuid())
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(invoice_db)?;
        audit_invoice(
            &mut tx,
            meta,
            "finance.sales_invoice_cancelled",
            id.as_uuid(),
            Some(reason),
            json!({}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &()).await?;
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(invoice_db)?;
        Ok(saved)
    }

    async fn get_invoice(
        &self,
        organization: OrganizationId,
        id: SalesInvoiceId,
    ) -> AppResult<Option<SalesInvoice>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id).await
    }

    async fn list_invoices(
        &self,
        organization: OrganizationId,
        filter: &InvoiceFilter,
        page: Page,
    ) -> AppResult<Paged<InvoiceSummary>> {
        let search = filter
            .search
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| {
                format!(
                    "%{}%",
                    q.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            });
        let rows = sqlx::query(
            "SELECT i.id, i.status, i.year, i.number, i.order_id, o.number AS order_number,
                    i.customer_id, i.customer_code, i.customer_name,
                    i.document_style::text AS style, i.site_id, b.name AS site_name,
                    i.invoice_date, i.due_date, i.net::text AS net_text, i.vat::text AS vat_text,
                    i.gross::text AS gross_text,
                    (SELECT oi.balance_due::text FROM finance_lines fl
                     JOIN finance_open_items oi ON oi.line_id = fl.id
                     WHERE fl.entry_id = i.entry_id AND fl.customer_id = i.customer_id
                       AND oi.side = 'debit'
                     ORDER BY fl.line_no LIMIT 1) AS balance_text,
                    (SELECT count(*) FROM sales_invoice_lines il WHERE il.invoice_id = i.id)
                      AS line_count,
                    i.version
             FROM sales_invoices i
             JOIN sales_orders o ON o.id = i.order_id
             JOIN branches b ON b.id = i.site_id
             WHERE i.organization_id = $1
               AND ($2::text IS NULL OR i.status::text = $2)
               AND ($3::uuid IS NULL OR i.customer_id = $3)
               AND ($4::uuid IS NULL OR i.site_id = $4)
               AND ($5::date IS NULL OR i.invoice_date >= $5)
               AND ($6::date IS NULL OR i.invoice_date <= $6)
               AND ($7::text IS NULL OR i.customer_name ILIKE $7 OR i.customer_code ILIKE $7
                    OR ('SO-' || lpad(o.number::text, 5, '0')) ILIKE $7
                    OR ('INV-' || i.year || '-' || lpad(i.number::text, 5, '0')) ILIKE $7)
               AND ($8::uuid IS NULL OR (i.created_at, i.id) <
                    (SELECT created_at, id FROM sales_invoices
                     WHERE organization_id = $1 AND id = $8))
             ORDER BY i.created_at DESC, i.id DESC
             LIMIT $9",
        )
        .bind(organization.as_uuid())
        .bind(filter.status.map(InvoiceStatus::as_str))
        .bind(filter.customer.map(|c| c.as_uuid()))
        .bind(filter.site.map(|s| s.as_uuid()))
        .bind(filter.from)
        .bind(filter.to)
        .bind(search)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|r| {
                let status: String = r.try_get("status").map_err(db)?;
                let style: String = r.try_get("style").map_err(db)?;
                let year: Option<i16> = r.try_get("year").map_err(db)?;
                let number: Option<i64> = r.try_get("number").map_err(db)?;
                let balance: Option<String> = r.try_get("balance_text").map_err(db)?;
                let money = |c: &str| -> AppResult<_> {
                    parse_money(&r.try_get::<String, _>(c).map_err(db)?)
                };
                Ok(InvoiceSummary {
                    id: SalesInvoiceId::from_uuid(r.try_get("id").map_err(db)?),
                    status: parse(&status, "invoice status")?,
                    code: year
                        .zip(number)
                        .map(|(y, n)| document_code("INV", i32::from(y), n)),
                    order_id: SalesOrderId::from_uuid(r.try_get("order_id").map_err(db)?),
                    order_number: r.try_get("order_number").map_err(db)?,
                    customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
                    customer_code: r.try_get("customer_code").map_err(db)?,
                    customer_name: r.try_get("customer_name").map_err(db)?,
                    document_style: parse(&style, "document style")?,
                    site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
                    site_name: r.try_get("site_name").map_err(db)?,
                    invoice_date: r.try_get("invoice_date").map_err(db)?,
                    due_date: r.try_get("due_date").map_err(db)?,
                    net: money("net_text")?,
                    vat: money("vat_text")?,
                    gross: money("gross_text")?,
                    balance_due: balance.map(|b| parse_money(&b)).transpose()?,
                    line_count: r.try_get("line_count").map_err(db)?,
                    version: r.try_get("version").map_err(db)?,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        Ok(Paged {
            next_cursor: more.then(|| items.last().map(|i| i.id.as_uuid())).flatten(),
            items,
        })
    }

    async fn ready_to_invoice(
        &self,
        organization: OrganizationId,
        filter: &ReadyFilter,
        limit: u32,
    ) -> AppResult<Vec<ReadyDelivery>> {
        let rows = sqlx::query(
            "SELECT d.id, d.order_id, o.number AS order_number, d.line_no, d.delivered_on,
                    d.stop_id, o.customer_id, c.name AS customer_name, o.site_id,
                    b.name AS site_name, l.sku_id, p.display_label AS product_name, l.unit_code,
                    d.quantity, l.unit_price::text AS price_text,
                    sales_order_complete(o.id) AS order_complete
             FROM sales_deliveries d
             JOIN sales_orders o ON o.id = d.order_id
             JOIN sales_order_lines l ON l.order_id = d.order_id AND l.line_no = d.line_no
             JOIN customers c ON c.id = o.customer_id
             JOIN branches b ON b.id = o.site_id
             JOIN skus s ON s.id = l.sku_id
             JOIN products p ON p.id = s.product_id
             WHERE d.organization_id = $1 AND l.unit_price IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM sales_invoice_lines il
                               WHERE il.delivery_id = d.id AND il.released_at IS NULL)
               AND NOT sales_delivery_billed_before($1, o.customer_id, d.delivered_on)
               AND ($2::uuid IS NULL OR o.site_id = $2)
               AND ($3::uuid IS NULL OR o.customer_id = $3)
               AND ($4::date IS NULL OR d.delivered_on >= $4)
               AND ($5::date IS NULL OR d.delivered_on <= $5)
             ORDER BY d.delivered_on, o.number, d.line_no, d.id
             LIMIT $6",
        )
        .bind(organization.as_uuid())
        .bind(filter.site.map(|s| s.as_uuid()))
        .bind(filter.customer.map(|c| c.as_uuid()))
        .bind(filter.from)
        .bind(filter.to)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(ReadyDelivery {
                    delivery_id: r.try_get("id").map_err(db)?,
                    order_id: SalesOrderId::from_uuid(r.try_get("order_id").map_err(db)?),
                    order_number: r.try_get("order_number").map_err(db)?,
                    order_line_no: r.try_get("line_no").map_err(db)?,
                    delivered_on: r.try_get("delivered_on").map_err(db)?,
                    stop_id: r.try_get("stop_id").map_err(db)?,
                    customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
                    customer_name: r.try_get("customer_name").map_err(db)?,
                    site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
                    site_name: r.try_get("site_name").map_err(db)?,
                    sku_id: r.try_get("sku_id").map_err(db)?,
                    product_name: r.try_get("product_name").map_err(db)?,
                    unit_code: r.try_get("unit_code").map_err(db)?,
                    quantity: r.try_get("quantity").map_err(db)?,
                    unit_price: decimal(&r.try_get::<String, _>("price_text").map_err(db)?)?,
                    order_complete: r.try_get("order_complete").map_err(db)?,
                })
            })
            .collect()
    }

    async fn invoice_recipient(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> AppResult<(String, Option<InvoiceRecipient>)> {
        let name: String = sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
            .bind(organization.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db)?;
        let row = sqlx::query(
            "SELECT name, email, phone_normalized FROM customer_contacts
             WHERE organization_id = $1 AND customer_id = $2
               AND (receives_invoices OR is_primary)
               AND (email IS NOT NULL OR phone_normalized IS NOT NULL)
             ORDER BY receives_invoices DESC, (purpose = 'accounts') DESC, position
             LIMIT 1",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        let recipient = row
            .map(|r| -> AppResult<_> {
                Ok(InvoiceRecipient {
                    name: r.try_get("name").map_err(db)?,
                    email: r.try_get("email").map_err(db)?,
                    phone: r.try_get("phone_normalized").map_err(db)?,
                })
            })
            .transpose()?;
        Ok((name, recipient))
    }

    async fn known_products(
        &self,
        organization: OrganizationId,
        ids: &[Uuid],
    ) -> AppResult<BTreeSet<Uuid>> {
        if ids.is_empty() {
            return Ok(BTreeSet::new());
        }
        let rows: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM products WHERE organization_id = $1 AND id = ANY($2)",
        )
        .bind(organization.as_uuid())
        .bind(ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        Ok(rows.into_iter().collect())
    }
}
