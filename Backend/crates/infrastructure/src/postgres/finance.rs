//! Finance sub-ledger store (plan `finance`, phase 1; migrations `finance_ledger`,
//! `finance_matching`). The database numbers each entry, refuses closed months and checks the
//! posting rules at commit; this module maps those refusals to business errors and audits every
//! write in the same transaction.

use medina_application::context::{Actor, CommandMeta, Page, Paged};
use medina_application::ports::finance::{
    AccountRow, EntryFilter, EntryLink, EntryStatus, EntrySummary, FinanceStore, JournalRow,
    LineMatch, MatchRecord, NewMatch, PostedEntry, PostedLine,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::{
    EntryDraft, LineDraft, Partner, Side, Source, document_code, mirror,
};
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceAccountId, FinanceEntryId, FinanceJournalId, FinanceLineId,
    FinanceMatchId, OrganizationId, SupplierId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, constraint, db};

const FOREIGN_KEY: &str = "23503";

pub(crate) fn user(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("finance entries are posted by signed-in staff".into()))
}

/// The identity-provider session the user acted through, kept with what they posted.
fn session(meta: &CommandMeta) -> Option<&str> {
    match &meta.actor {
        Actor::User { session_id, .. } => session_id.as_deref(),
        Actor::OperatorCli { .. } | Actor::Service { .. } => None,
    }
}

fn money(row: &PgRow, column: &str) -> AppResult<Money> {
    let text: String = row.try_get(column).map_err(db)?;
    parse_money(&text)
}

/// The database's refusals, as business errors. `what` names the missing record for a foreign
/// key failure (an account, a journal, a line…).
pub(crate) fn refused(e: sqlx::Error, what: &'static str) -> AppError {
    let message = e
        .as_database_error()
        .map(|d| d.message().to_owned())
        .unwrap_or_default();
    match constraint(&e) {
        Some((state, c)) => match c.as_str() {
            "finance_period_closed" => AppError::Precondition {
                code: "PERIOD_CLOSED",
                message,
            },
            "finance_cash_day_closed" => AppError::Precondition {
                code: "DAY_CLOSED",
                message,
            },
            "finance_entries_rules" => AppError::Precondition {
                code: "ENTRY_RULES",
                message,
            },
            "finance_entries_reversal_unmatched" => AppError::Precondition {
                code: "MATCHED_PAYMENTS",
                message: "this entry has payments matched to it: unmatch them before reversing"
                    .into(),
            },
            "vat_relief_live" => AppError::Precondition {
                code: "VAT_RELIEF_LIVE",
                message,
            },
            "sales_invoices_credit_notes" => AppError::Precondition {
                code: "INVOICE_HAS_CREDIT_NOTES",
                message: "this invoice has credit notes: cancel them, or reverse the posted ones, \
                          before reversing the invoice"
                    .into(),
            },
            "finance_entries_reversed_once" => AppError::Duplicate {
                code: "ALREADY_REVERSED",
                message: "this entry is already reversed".into(),
            },
            "finance_entries_source_once" => AppError::Duplicate {
                code: "ALREADY_POSTED",
                message: "this document already has a posted entry".into(),
            },
            "finance_entries_second_person" => AppError::SelfApproval,
            "finance_open_items_within" => AppError::Precondition {
                code: "MATCH_TOO_LARGE",
                message: "the amount is more than a line still owes".into(),
            },
            "finance_matches_sides" | "finance_matches_same_partner" => AppError::Precondition {
                code: "MATCH_MISMATCH",
                message,
            },
            "finance_matches_fixed" => {
                AppError::InvalidState("this match was already undone".into())
            }
            // Finance F3: money set aside for an order by a balance hold (4.2.7).
            "customer_balance_holds_within" => AppError::Precondition {
                code: "BALANCE_HELD",
                message: "this money is held for an order or a refund: release the hold, or \
                          reject the refund, first"
                    .into(),
            },
            // Finance F6: a refund's money is available again only when it is returned.
            "customer_refunds_match" => AppError::Precondition {
                code: "PAYMENT_HAS_REFUND",
                message,
            },
            _ if state == FOREIGN_KEY => AppError::NotFound(what),
            _ => db(e),
        },
        None => db(e),
    }
}

/// Posts an entry on the caller's transaction and audits it. Documents of later phases (bills,
/// payments, invoices) call this inside their own transaction; the rules run at its commit.
pub(crate) async fn post_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    entry: &EntryDraft,
    reverses: Option<(FinanceEntryId, &str)>,
) -> AppResult<FinanceEntryId> {
    let id = FinanceEntryId::new();
    let poster = user(meta)?;
    sqlx::query(
        "INSERT INTO finance_entries (id, organization_id, branch_id, journal_id, year, number,
                                      entry_date, source_type, source_id, description,
                                      reverses_entry_id, reason, posted_by, approved_by,
                                      session_id, request_id)
         VALUES ($1, $2, $3, $4, 0, 1, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(entry.branch.as_uuid())
    .bind(entry.journal.as_uuid())
    .bind(entry.date)
    .bind(&entry.source.kind)
    .bind(entry.source.id)
    .bind(entry.description.as_deref())
    .bind(reverses.map(|(r, _)| r.as_uuid()))
    .bind(reverses.map(|(_, why)| why))
    .bind(poster.as_uuid())
    .bind(entry.approved_by.map(|u| u.as_uuid()))
    .bind(session(meta))
    .bind(meta.request_id.as_deref())
    .execute(&mut *conn)
    .await
    .map_err(|e| refused(e, "branch or journal"))?;
    for (i, line) in entry.lines.iter().enumerate() {
        insert_line(conn, meta.organization_id, id, i, line).await?;
    }
    let (year, number): (i16, i64) =
        sqlx::query_as("SELECT year, number FROM finance_entries WHERE id = $1")
            .bind(id.as_uuid())
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
    let total = entry
        .lines
        .iter()
        .filter(|l| l.side == Side::Debit)
        .try_fold(Money::ZERO, |t, l| t.checked_add(l.amount))
        .ok_or_else(|| AppError::internal("entry total out of range"))?;
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: if reverses.is_some() {
                "finance.entry_reversed"
            } else {
                "finance.entry_posted"
            },
            object_type: "finance_entry",
            object_id: Some(id.as_uuid()),
            reason: reverses.map(|(_, why)| why),
            changes: json!({
                "code": document_code("JE", i32::from(year), number),
                "entry_date": entry.date.to_string(),
                "journal_id": entry.journal.as_uuid(),
                "source_type": entry.source.kind,
                "source_id": entry.source.id,
                "reverses": reverses.map(|(r, _)| r.as_uuid()),
                "total": total.to_string(),
                "lines": entry.lines.len(),
            }),
        },
    )
    .await?;
    Ok(id)
}

async fn insert_line(
    conn: &mut PgConnection,
    org: OrganizationId,
    entry: FinanceEntryId,
    index: usize,
    line: &LineDraft,
) -> AppResult<()> {
    let (customer, supplier) = match line.partner {
        Partner::None => (None, None),
        Partner::Customer(c) => (Some(c.as_uuid()), None),
        Partner::Supplier(s) => (None, Some(s.as_uuid())),
    };
    let amount = line.amount.to_string();
    let (debit, credit) = match line.side {
        Side::Debit => (amount.as_str(), "0"),
        Side::Credit => ("0", amount.as_str()),
    };
    sqlx::query(
        "INSERT INTO finance_lines (id, entry_id, line_no, organization_id, account_id, customer_id,
                                    supplier_id, description, tax_code, due_date, debit, credit)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11::numeric, $12::numeric)",
    )
    .bind(FinanceLineId::new().as_uuid())
    .bind(entry.as_uuid())
    .bind(i16::try_from(index + 1).map_err(AppError::internal)?)
    .bind(org.as_uuid())
    .bind(line.account.as_uuid())
    .bind(customer)
    .bind(supplier)
    .bind(line.description.as_deref())
    .bind(line.tax_code.as_deref())
    .bind(line.due_date)
    .bind(debit)
    .bind(credit)
    .execute(&mut *conn)
    .await
    .map_err(|e| refused(e, "account, customer or supplier"))?;
    Ok(())
}

/// The entry code as SQL, for search and links: `JE-2026-01390`.
const ENTRY_CODE: &str = "'JE-' || {t}.year || '-' || lpad({t}.number::text, 5, '0')";

fn code_sql(table: &str) -> String {
    ENTRY_CODE.replace("{t}", table)
}

fn link(row: &PgRow, prefix: &str) -> AppResult<Option<EntryLink>> {
    let Some(id) = row
        .try_get::<Option<Uuid>, _>(format!("{prefix}_id").as_str())
        .map_err(db)?
    else {
        return Ok(None);
    };
    Ok(Some(EntryLink {
        id: FinanceEntryId::from_uuid(id),
        code: row.try_get(format!("{prefix}_code").as_str()).map_err(db)?,
        entry_date: row.try_get(format!("{prefix}_date").as_str()).map_err(db)?,
        reason: row
            .try_get(format!("{prefix}_reason").as_str())
            .map_err(db)?,
    }))
}

async fn load_entry(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: FinanceEntryId,
) -> AppResult<Option<PostedEntry>> {
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT e.id, e.year, e.number, e.entry_date, e.branch_id, b.name AS branch_name,
                e.journal_id, j.code AS journal_code, j.name AS journal_name, e.source_type,
                e.source_id, e.description, e.reason, e.posted_by, pu.display_name AS posted_by_name,
                e.approved_by, au.display_name AS approved_by_name, e.posted_at,
                o.id AS reverses_id, {o_code} AS reverses_code, o.entry_date AS reverses_date,
                e.reason AS reverses_reason,
                r.id AS reversed_by_id, {r_code} AS reversed_by_code,
                r.entry_date AS reversed_by_date, r.reason AS reversed_by_reason
         FROM finance_entries e
         JOIN finance_journals j ON j.id = e.journal_id
         JOIN branches b ON b.id = e.branch_id
         JOIN users pu ON pu.id = e.posted_by
         LEFT JOIN users au ON au.id = e.approved_by
         LEFT JOIN finance_entries o ON o.id = e.reverses_entry_id
         LEFT JOIN finance_entries r ON r.reverses_entry_id = e.id
         WHERE e.organization_id = $1 AND e.id = $2",
        o_code = code_sql("o"),
        r_code = code_sql("r"),
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let matches = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT m.id, l.id AS line_id, ol.id AS other_line, oe.id AS other_entry,
                {oe_code} AS other_entry_code, m.amount::text AS amount, m.matched_at,
                m.undone_at, m.undo_reason
         FROM finance_lines l
         JOIN finance_matches m ON l.id IN (m.debit_line_id, m.credit_line_id)
         JOIN finance_lines ol
           ON ol.id = CASE WHEN m.debit_line_id = l.id THEN m.credit_line_id ELSE m.debit_line_id END
         JOIN finance_entries oe ON oe.id = ol.entry_id
         WHERE l.entry_id = $1
         ORDER BY m.matched_at, m.id",
        oe_code = code_sql("oe"),
    )))
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut lines = sqlx::query(
        "SELECT l.id, l.line_no, l.account_id, a.code AS account_code, a.name AS account_name,
                l.customer_id, l.supplier_id, coalesce(c.name, s.name) AS partner_name,
                l.description, l.tax_code, l.due_date,
                l.debit::text AS debit, l.credit::text AS credit,
                o.balance_due::text AS balance_due
         FROM finance_lines l
         JOIN finance_accounts a ON a.id = l.account_id
         LEFT JOIN customers c ON c.id = l.customer_id
         LEFT JOIN suppliers s ON s.id = l.supplier_id
         LEFT JOIN finance_open_items o ON o.line_id = l.id
         WHERE l.entry_id = $1 ORDER BY l.line_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(line_row)
    .collect::<AppResult<Vec<_>>>()?;
    for m in &matches {
        let line = FinanceLineId::from_uuid(m.try_get("line_id").map_err(db)?);
        let Some(target) = lines.iter_mut().find(|l| l.id == line) else {
            continue;
        };
        target.matches.push(LineMatch {
            id: FinanceMatchId::from_uuid(m.try_get("id").map_err(db)?),
            other_line: FinanceLineId::from_uuid(m.try_get("other_line").map_err(db)?),
            other_entry: FinanceEntryId::from_uuid(m.try_get("other_entry").map_err(db)?),
            other_entry_code: m.try_get("other_entry_code").map_err(db)?,
            amount: money(m, "amount")?,
            matched_at: m.try_get("matched_at").map_err(db)?,
            undone_at: m.try_get("undone_at").map_err(db)?,
            undo_reason: m.try_get("undo_reason").map_err(db)?,
        });
    }
    let year: i16 = row.try_get("year").map_err(db)?;
    let number: i64 = row.try_get("number").map_err(db)?;
    Ok(Some(PostedEntry {
        id,
        code: document_code("JE", i32::from(year), number),
        year: i32::from(year),
        number,
        entry_date: row.try_get("entry_date").map_err(db)?,
        branch_id: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
        branch_name: row.try_get("branch_name").map_err(db)?,
        journal_id: FinanceJournalId::from_uuid(row.try_get("journal_id").map_err(db)?),
        journal_code: row.try_get("journal_code").map_err(db)?,
        journal_name: row.try_get("journal_name").map_err(db)?,
        source: Source {
            kind: row.try_get("source_type").map_err(db)?,
            id: row.try_get("source_id").map_err(db)?,
        },
        description: row.try_get("description").map_err(db)?,
        reverses: link(&row, "reverses")?,
        reversed_by: link(&row, "reversed_by")?,
        reason: row.try_get("reason").map_err(db)?,
        posted_by: UserId::from_uuid(row.try_get("posted_by").map_err(db)?),
        posted_by_name: row.try_get("posted_by_name").map_err(db)?,
        approved_by: row
            .try_get::<Option<Uuid>, _>("approved_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        approved_by_name: row.try_get("approved_by_name").map_err(db)?,
        posted_at: row.try_get("posted_at").map_err(db)?,
        lines,
    }))
}

fn line_row(r: &PgRow) -> AppResult<PostedLine> {
    let debit = money(r, "debit")?;
    let credit = money(r, "credit")?;
    let customer: Option<Uuid> = r.try_get("customer_id").map_err(db)?;
    let supplier: Option<Uuid> = r.try_get("supplier_id").map_err(db)?;
    let partner = match (customer, supplier) {
        (Some(c), _) => Partner::Customer(CustomerId::from_uuid(c)),
        (None, Some(s)) => Partner::Supplier(SupplierId::from_uuid(s)),
        (None, None) => Partner::None,
    };
    let due: Option<String> = r.try_get("balance_due").map_err(db)?;
    Ok(PostedLine {
        id: FinanceLineId::from_uuid(r.try_get("id").map_err(db)?),
        line_no: r.try_get("line_no").map_err(db)?,
        account_id: FinanceAccountId::from_uuid(r.try_get("account_id").map_err(db)?),
        account_code: r.try_get("account_code").map_err(db)?,
        account_name: r.try_get("account_name").map_err(db)?,
        partner,
        partner_name: r.try_get("partner_name").map_err(db)?,
        description: r.try_get("description").map_err(db)?,
        tax_code: r.try_get("tax_code").map_err(db)?,
        due_date: r.try_get("due_date").map_err(db)?,
        side: if debit.is_zero() {
            Side::Credit
        } else {
            Side::Debit
        },
        amount: if debit.is_zero() { credit } else { debit },
        balance_due: due.map(|t| parse_money(&t)).transpose()?,
        matches: Vec::new(),
    })
}

pub(crate) fn parse_money(text: &str) -> AppResult<Money> {
    let value = Decimal::from_str_exact(text).map_err(AppError::internal)?;
    Money::from_decimal("amount", value).map_err(AppError::internal)
}

async fn list_entries_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    filter: &EntryFilter,
    page: Page,
) -> AppResult<Paged<EntrySummary>> {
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
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "         SELECT e.id, e.year, e.number, e.entry_date, e.journal_id, j.code AS journal_code,
                j.name AS journal_name, e.branch_id, b.name AS branch_name, e.source_type,
                e.source_id, e.description,
                o.id AS reverses_id, {o_code} AS reverses_code, o.entry_date AS reverses_date,
                e.reason AS reverses_reason,
                (r.id IS NOT NULL) AS reversed, p.n AS partner_count,
                CASE WHEN p.n = 1 THEN p.name END AS partner_name, p.total
         FROM finance_entries e
         JOIN finance_journals j ON j.id = e.journal_id
         JOIN branches b ON b.id = e.branch_id
         CROSS JOIN LATERAL (
             SELECT count(DISTINCT coalesce(l.customer_id, l.supplier_id)) AS n,
                    min(coalesce(c.name, s.name)) AS name, sum(l.debit)::text AS total
             FROM finance_lines l
             LEFT JOIN customers c ON c.id = l.customer_id
             LEFT JOIN suppliers s ON s.id = l.supplier_id
             WHERE l.entry_id = e.id
         ) p
         LEFT JOIN finance_entries o ON o.id = e.reverses_entry_id
         LEFT JOIN finance_entries r ON r.reverses_entry_id = e.id
         WHERE e.organization_id = $1
           AND ($2::uuid IS NULL OR e.journal_id = $2)
           AND ($3::boolean IS NULL OR (r.id IS NOT NULL) = $3)
           AND ($4::date IS NULL OR e.entry_date >= date_trunc('month', $4::date)
                                 AND e.entry_date < date_trunc('month', $4::date) + interval '1 month')
           AND ($5::uuid IS NULL OR e.branch_id = $5)
           AND ($6::uuid IS NULL OR EXISTS (SELECT 1 FROM finance_lines al
                                            WHERE al.entry_id = e.id AND al.account_id = $6))
           AND ($7::text IS NULL OR {e_code} ILIKE $7
                OR EXISTS (SELECT 1 FROM finance_lines sl
                           LEFT JOIN customers sc ON sc.id = sl.customer_id
                           LEFT JOIN suppliers ss ON ss.id = sl.supplier_id
                           WHERE sl.entry_id = e.id AND coalesce(sc.name, ss.name) ILIKE $7))
           AND ($8::uuid IS NULL OR (e.entry_date, e.number) <
                (SELECT entry_date, number FROM finance_entries
                 WHERE organization_id = $1 AND id = $8))
         ORDER BY e.entry_date DESC, e.number DESC
         LIMIT $9",
        o_code = code_sql("o"),
        e_code = code_sql("e"),
    )))
    .bind(org.as_uuid())
    .bind(filter.journal.map(|j| j.as_uuid()))
    .bind(filter.status.map(|s| s == EntryStatus::Reversed))
    .bind(filter.month)
    .bind(filter.branch.map(|b| b.as_uuid()))
    .bind(filter.account.map(|a| a.as_uuid()))
    .bind(search)
    .bind(page.after)
    .bind(i64::from(page.limit) + 1)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut items = rows
        .iter()
        .map(|row| {
            let year: i16 = row.try_get("year").map_err(db)?;
            let number: i64 = row.try_get("number").map_err(db)?;
            let reversed: bool = row.try_get("reversed").map_err(db)?;
            Ok(EntrySummary {
                id: FinanceEntryId::from_uuid(row.try_get("id").map_err(db)?),
                code: document_code("JE", i32::from(year), number),
                entry_date: row.try_get("entry_date").map_err(db)?,
                journal_id: FinanceJournalId::from_uuid(row.try_get("journal_id").map_err(db)?),
                journal_code: row.try_get("journal_code").map_err(db)?,
                journal_name: row.try_get("journal_name").map_err(db)?,
                branch_id: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
                branch_name: row.try_get("branch_name").map_err(db)?,
                source: Source {
                    kind: row.try_get("source_type").map_err(db)?,
                    id: row.try_get("source_id").map_err(db)?,
                },
                description: row.try_get("description").map_err(db)?,
                reverses: link(row, "reverses")?,
                status: if reversed {
                    EntryStatus::Reversed
                } else {
                    EntryStatus::Posted
                },
                partner_name: row.try_get("partner_name").map_err(db)?,
                partner_count: row.try_get("partner_count").map_err(db)?,
                total: money(row, "total")?,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
    let next_cursor = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|i| i.id.as_uuid())
    } else {
        None
    };
    Ok(Paged { items, next_cursor })
}

const MATCH_SELECT: &str = "SELECT id, debit_line_id, credit_line_id, amount::text AS amount,
        matched_by, matched_at, undone_by, undone_at, undo_reason
    FROM finance_matches";

async fn load_match(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: FinanceMatchId,
) -> AppResult<MatchRecord> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{MATCH_SELECT} WHERE organization_id = $1 AND id = $2"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("match"))?;
    Ok(MatchRecord {
        id,
        debit_line: FinanceLineId::from_uuid(row.try_get("debit_line_id").map_err(db)?),
        credit_line: FinanceLineId::from_uuid(row.try_get("credit_line_id").map_err(db)?),
        amount: money(&row, "amount")?,
        matched_by: UserId::from_uuid(row.try_get("matched_by").map_err(db)?),
        matched_at: row.try_get("matched_at").map_err(db)?,
        undone_by: row
            .try_get::<Option<Uuid>, _>("undone_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        undone_at: row.try_get("undone_at").map_err(db)?,
        undo_reason: row.try_get("undo_reason").map_err(db)?,
    })
}

/// Inserts and audits a match on the caller's transaction.
pub(crate) async fn match_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    new: &NewMatch,
) -> AppResult<FinanceMatchId> {
    let id = FinanceMatchId::new();
    sqlx::query(
        "INSERT INTO finance_matches (id, organization_id, debit_line_id, credit_line_id, amount,
                                      matched_by, session_id, request_id)
         VALUES ($1, $2, $3, $4, $5::numeric, $6, $7, $8)",
    )
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(new.debit_line.as_uuid())
    .bind(new.credit_line.as_uuid())
    .bind(new.amount.to_string())
    .bind(user(meta)?.as_uuid())
    .bind(session(meta))
    .bind(meta.request_id.as_deref())
    .execute(&mut *conn)
    .await
    .map_err(|e| refused(e, "open line"))?;
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "finance.lines_matched",
            object_type: "finance_match",
            object_id: Some(id.as_uuid()),
            reason: None,
            changes: json!({
                "debit_line": new.debit_line.as_uuid(),
                "credit_line": new.credit_line.as_uuid(),
                "amount": new.amount.to_string(),
            }),
        },
    )
    .await?;
    Ok(id)
}

/// Entries whose document has its own reversal are not reversed from the journal: a write-off
/// is reversed from the write-off, which undoes its matches so the invoices owe again, queues
/// the credit rules and records who reversed it and why.
async fn refuse_own_reversal(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    entry: FinanceEntryId,
) -> AppResult<()> {
    let source: Option<String> = sqlx::query_scalar(
        "SELECT source_type FROM finance_entries WHERE organization_id = $1 AND id = $2",
    )
    .bind(meta.organization_id.as_uuid())
    .bind(entry.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    if source.as_deref() == Some("write_off") {
        return Err(AppError::Precondition {
            code: "USE_WRITE_OFF_REVERSE",
            message: "this entry is a write-off: reverse it from the write-off".into(),
        });
    }
    if matches!(source.as_deref(), Some("vat_relief" | "vat_relief_refund")) {
        return Err(AppError::Precondition {
            code: "USE_VAT_RELIEF_REFUSED",
            message: "this entry is VAT bad-debt relief: record KRA's refusal on the claim".into(),
        });
    }
    if source.as_deref() == Some("customer_refund") {
        return Err(AppError::Precondition {
            code: "USE_REFUND_RETURN",
            message: "this entry is a refund: record on the refund that the money came back".into(),
        });
    }
    Ok(())
}

/// Posts the mirror of an entry on `date` and settles each of its open lines with the mirror,
/// in the caller's transaction. The entry must have no live matches.
pub(crate) async fn reverse_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    entry: FinanceEntryId,
    date: Date,
    reason: &str,
) -> AppResult<FinanceEntryId> {
    let org = meta.organization_id;
    // Lock the original so two reversals of it queue rather than race.
    let original = sqlx::query(
        "SELECT id FROM finance_entries WHERE organization_id = $1 AND id = $2 FOR SHARE",
    )
    .bind(org.as_uuid())
    .bind(entry.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    if original.is_none() {
        return Err(AppError::NotFound("journal entry"));
    }
    let original = load_entry(&mut *conn, org, entry)
        .await?
        .ok_or(AppError::NotFound("journal entry"))?;
    if original.reverses.is_some() {
        return Err(AppError::Precondition {
            code: "ENTRY_RULES",
            message: "a reversal is not reversed".into(),
        });
    }
    if original.reversed_by.is_some() {
        return Err(AppError::Duplicate {
            code: "ALREADY_REVERSED",
            message: "this entry is already reversed".into(),
        });
    }
    let lines: Vec<LineDraft> = original
        .lines
        .iter()
        .map(|l| LineDraft {
            account: l.account_id,
            partner: l.partner,
            description: l.description.clone(),
            tax_code: l.tax_code.clone(),
            due_date: l.due_date,
            side: l.side,
            amount: l.amount,
        })
        .collect();
    let draft = EntryDraft {
        branch: original.branch_id,
        journal: original.journal_id,
        date,
        source: Source {
            kind: "entry_reversal".into(),
            id: entry.as_uuid(),
        },
        description: Some(format!("Reversal of {}", original.code)),
        approved_by: None,
        lines: mirror(&lines),
    };
    let id = post_in(&mut *conn, meta, &draft, Some((entry, reason))).await?;
    // Settle each open line of the original with its mirror on the reversal.
    let reversal = load_entry(&mut *conn, org, id)
        .await?
        .ok_or(AppError::NotFound("journal entry"))?;
    for (before, after) in original.lines.iter().zip(&reversal.lines) {
        if let (Some(due), Some(_)) = (before.balance_due, after.balance_due) {
            if due.is_zero() {
                continue;
            }
            let (debit_line, credit_line) = match before.side {
                Side::Debit => (before.id, after.id),
                Side::Credit => (after.id, before.id),
            };
            match_in(
                &mut *conn,
                meta,
                &NewMatch {
                    debit_line,
                    credit_line,
                    amount: due,
                },
            )
            .await?;
        }
    }
    Ok(id)
}

/// Undoes a live match, in the caller's transaction.
pub(crate) async fn unmatch_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    id: FinanceMatchId,
    reason: &str,
) -> AppResult<()> {
    let org = meta.organization_id;
    let done = sqlx::query(
        "UPDATE finance_matches SET undone_by = $3, undone_at = now(), undo_reason = $4
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .bind(user(meta)?.as_uuid())
    .bind(reason)
    .execute(&mut *conn)
    .await
    .map_err(|e| refused(e, "match"))?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound("match"));
    }
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "finance.lines_unmatched",
            object_type: "finance_match",
            object_id: Some(id.as_uuid()),
            reason: Some(reason),
            changes: json!({}),
        },
    )
    .await?;
    Ok(())
}

impl FinanceStore for PgDirectory {
    async fn post_entry(&self, meta: &CommandMeta, entry: &EntryDraft) -> AppResult<PostedEntry> {
        const SCOPE: &str = "finance.entry.post";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<FinanceEntryId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let id = post_in(&mut tx, meta, entry, None).await?;
                complete(&mut tx, meta, SCOPE, &id).await?;
                id
            }
        };
        let saved = load_entry(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("journal entry"))?;
        tx.commit().await.map_err(|e| refused(e, "account"))?;
        Ok(saved)
    }

    async fn reverse_entry(
        &self,
        meta: &CommandMeta,
        entry: FinanceEntryId,
        date: Date,
        reason: &str,
    ) -> AppResult<PostedEntry> {
        const SCOPE: &str = "finance.entry.reverse";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<FinanceEntryId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                refuse_own_reversal(&mut tx, meta, entry).await?;
                let id = reverse_in(&mut tx, meta, entry, date, reason).await?;
                complete(&mut tx, meta, SCOPE, &id).await?;
                id
            }
        };
        let saved = load_entry(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("journal entry"))?;
        tx.commit().await.map_err(|e| refused(e, "journal entry"))?;
        Ok(saved)
    }

    async fn match_lines(&self, meta: &CommandMeta, new: &NewMatch) -> AppResult<MatchRecord> {
        const SCOPE: &str = "finance.lines.match";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<FinanceMatchId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let id = match_in(&mut tx, meta, new).await?;
                complete(&mut tx, meta, SCOPE, &id).await?;
                id
            }
        };
        let saved = load_match(&mut tx, org, id).await?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }

    async fn unmatch(
        &self,
        meta: &CommandMeta,
        id: FinanceMatchId,
        reason: &str,
    ) -> AppResult<MatchRecord> {
        const SCOPE: &str = "finance.lines.unmatch";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<FinanceMatchId>(&mut tx, meta, SCOPE).await? {
            unmatch_in(&mut tx, meta, id, reason).await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = load_match(&mut tx, org, id).await?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }

    async fn get_entry(
        &self,
        organization: OrganizationId,
        id: FinanceEntryId,
    ) -> AppResult<Option<PostedEntry>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_entry(&mut conn, organization, id).await
    }

    async fn list_accounts(&self, organization: OrganizationId) -> AppResult<Vec<AccountRow>> {
        sqlx::query(
            "SELECT id, code, name, kind::text AS kind, branch_id, active FROM finance_accounts
             WHERE organization_id = $1 ORDER BY code",
        )
        .bind(organization.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(AccountRow {
                id: FinanceAccountId::from_uuid(r.try_get("id").map_err(db)?),
                code: r.try_get("code").map_err(db)?,
                name: r.try_get("name").map_err(db)?,
                kind: r.try_get("kind").map_err(db)?,
                branch_id: r
                    .try_get::<Option<Uuid>, _>("branch_id")
                    .map_err(db)?
                    .map(BranchId::from_uuid),
                active: r.try_get("active").map_err(db)?,
            })
        })
        .collect()
    }

    async fn list_journals(&self, organization: OrganizationId) -> AppResult<Vec<JournalRow>> {
        sqlx::query(
            "SELECT id, code, name, kind::text AS kind, branch_id, active FROM finance_journals
             WHERE organization_id = $1 ORDER BY code",
        )
        .bind(organization.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(JournalRow {
                id: FinanceJournalId::from_uuid(r.try_get("id").map_err(db)?),
                code: r.try_get("code").map_err(db)?,
                name: r.try_get("name").map_err(db)?,
                kind: r.try_get("kind").map_err(db)?,
                branch_id: r
                    .try_get::<Option<Uuid>, _>("branch_id")
                    .map_err(db)?
                    .map(BranchId::from_uuid),
                active: r.try_get("active").map_err(db)?,
            })
        })
        .collect()
    }

    async fn list_entries(
        &self,
        organization: OrganizationId,
        filter: &EntryFilter,
        page: Page,
    ) -> AppResult<Paged<EntrySummary>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        list_entries_in(&mut conn, organization, filter, page).await
    }
}
