//! Reading M-Pesa and bank statement files (plan `finance` phase 6; designs F7, F8). No real
//! export was available, so the reader is forgiving: it finds the header row below any
//! preamble, accepts the column names in `docs/statement_files.md`, reads Kenyan date and
//! amount styles, and reports a line it cannot read instead of refusing the file.

use medina_domain::shared::amount::Decimal;
use time::{Date, Month, Time};

use crate::error::{AppError, AppResult};
use crate::price_import::squash;

/// Where a statement comes from: the paybill or a bank account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementSource {
    Mpesa,
    Bank,
}

impl StatementSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mpesa => "mpesa",
            Self::Bank => "bank",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "mpesa" => Some(Self::Mpesa),
            "bank" => Some(Self::Bank),
            _ => None,
        }
    }
}

/// The most lines a statement file holds.
pub const MAX_LINES: usize = 5000;

/// The fields read, each with the column names it is found under (compared squashed).
const FIELDS: [(&str, &[&str]); 9] = [
    (
        "reference",
        &[
            "receiptno",
            "receipt",
            "receiptnumber",
            "transactionid",
            "reference",
            "ref",
            "bankreference",
            "referenceno",
            "chequeno",
        ],
    ),
    (
        "date",
        &[
            "completiontime",
            "transactiondate",
            "date",
            "postingdate",
            "transdate",
            "tranDate",
            "valuedate",
        ],
    ),
    (
        "money_in",
        &[
            "paidin",
            "moneyin",
            "credit",
            "credits",
            "deposit",
            "deposits",
            "creditamount",
        ],
    ),
    (
        "money_out",
        &[
            "withdrawn",
            "moneyout",
            "debit",
            "debits",
            "withdrawal",
            "withdrawals",
            "debitamount",
        ],
    ),
    ("amount", &["amount", "transactionamount"]),
    (
        "details",
        &[
            "details",
            "transactiondetails",
            "description",
            "narration",
            "particulars",
            "narrative",
        ],
    ),
    ("status", &["transactionstatus", "status"]),
    (
        "other_party",
        &["otherpartyinfo", "sender", "party", "otherparty"],
    ),
    (
        "account_ref",
        &[
            "acno",
            "accountreference",
            "accno",
            "billrefnumber",
            "accountref",
            "billreference",
        ],
    ),
];

/// One line read from a statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementLineIn {
    /// The file's row.
    pub row: u32,
    pub date: Date,
    pub time: Option<Time>,
    pub reference: String,
    pub details: Option<String>,
    /// `+2547…`, only when the full number is given (masked ones are never matched on).
    pub phone: Option<String>,
    pub payer_name: Option<String>,
    pub account_ref: Option<String>,
    /// Money in above zero, money out below.
    pub amount: Decimal,
}

/// A row left out, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedRow {
    pub row: u32,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadStatement {
    /// Each field and the file column it was read from.
    pub columns: Vec<(&'static str, String)>,
    pub lines: Vec<StatementLineIn>,
    pub skipped: Vec<SkippedRow>,
}

fn field_of(header: &str) -> Option<&'static str> {
    let h = squash(header);
    FIELDS
        .iter()
        .find(|(_, names)| names.iter().any(|n| n.to_lowercase() == h))
        .map(|(f, _)| *f)
}

/// Reads the rows of a statement file (as `read_cells` gives them).
pub fn read_statement(rows: Vec<(usize, Vec<String>)>) -> AppResult<ReadStatement> {
    let header_at = rows
        .iter()
        .take(30)
        .position(|(_, cells)| {
            let fields: Vec<_> = cells.iter().filter_map(|c| field_of(c)).collect();
            fields.contains(&"reference")
                && (fields.contains(&"money_in")
                    || fields.contains(&"money_out")
                    || fields.contains(&"amount"))
        })
        .ok_or_else(|| {
            AppError::field(
                "file",
                "no header row with a reference and an amount column (such as \"Receipt No.\" and \"Paid In\") in the first 30 rows",
            )
        })?;
    let mut rows = rows;
    let (_, header) = rows[header_at].clone();
    let body: Vec<_> = rows.drain(header_at + 1..).collect();
    let mut at: Vec<(&'static str, usize)> = Vec::new();
    for (i, h) in header.iter().enumerate() {
        if let Some(f) = field_of(h)
            && !at.iter().any(|(g, _)| *g == f)
        {
            at.push((f, i));
        }
    }
    if !at.iter().any(|(f, _)| *f == "date") {
        return Err(AppError::field(
            "file",
            "no date column (such as \"Completion Time\" or \"Transaction Date\")",
        ));
    }
    let data: Vec<_> = body
        .into_iter()
        .filter(|(_, cells)| cells.iter().any(|c| !c.trim().is_empty()))
        .collect();
    if data.len() > MAX_LINES {
        return Err(AppError::field(
            "file",
            format!("has {} lines; a file holds up to {MAX_LINES}", data.len()),
        ));
    }
    let columns = at.iter().map(|(f, i)| (*f, header[*i].clone())).collect();
    let mut lines = Vec::new();
    let mut skipped = Vec::new();
    for (n, cells) in data {
        let row = u32::try_from(n).unwrap_or(u32::MAX);
        let get = |f: &str| {
            at.iter()
                .find(|(g, _)| *g == f)
                .and_then(|(_, i)| cells.get(*i))
                .map(|v| v.trim())
                .filter(|v| !v.is_empty())
        };
        match line(row, &get) {
            Ok(Some(l)) => lines.push(l),
            Ok(None) => {}
            Err(reason) => skipped.push(SkippedRow { row, reason }),
        }
    }
    Ok(ReadStatement {
        columns,
        lines,
        skipped,
    })
}

fn line<'a>(
    row: u32,
    get: &dyn Fn(&str) -> Option<&'a str>,
) -> Result<Option<StatementLineIn>, String> {
    if let Some(status) = get("status")
        && !matches!(
            squash(status).as_str(),
            "completed" | "complete" | "success" | "successful"
        )
    {
        return Err(format!("status is \"{status}\", not completed"));
    }
    let reference = get("reference").ok_or("has no reference")?.to_owned();
    if reference.chars().count() > 100 {
        return Err("the reference is over 100 characters".into());
    }
    let raw_date = get("date").ok_or("has no date")?;
    let (date, time) =
        parse_date_time(raw_date).ok_or_else(|| format!("\"{raw_date}\" is not a date"))?;
    let amount = match get("amount") {
        Some(a) => amount(a).ok_or_else(|| format!("\"{a}\" is not an amount"))?,
        None => {
            let money_in = get("money_in")
                .map(|a| amount(a).ok_or_else(|| format!("\"{a}\" is not an amount")))
                .transpose()?
                .unwrap_or_default();
            let money_out = get("money_out")
                .map(|a| amount(a).ok_or_else(|| format!("\"{a}\" is not an amount")))
                .transpose()?
                .unwrap_or_default();
            money_in.abs() - money_out.abs()
        }
    };
    if amount.is_zero() {
        return Ok(None);
    }
    let details = get("details").map(|d| d.chars().take(500).collect::<String>());
    let (phone, payer_name) = match get("other_party") {
        Some(p) => party(p),
        None => details.as_deref().map(party_in_details).unwrap_or_default(),
    };
    let account_ref = get("account_ref")
        .map(str::to_owned)
        .or_else(|| details.as_deref().and_then(account_in_details));
    let mut amount = amount;
    amount.rescale(2);
    Ok(Some(StatementLineIn {
        row,
        date,
        time,
        reference,
        details,
        phone,
        payer_name,
        account_ref: account_ref.map(|a| a.chars().take(100).collect()),
        amount,
    }))
}

/// `30,000.00`, `30000`, `-350.00`, `(350.00)`; at most 2 places.
pub fn amount(raw: &str) -> Option<Decimal> {
    let t: String = raw.chars().filter(|c| !matches!(c, ',' | ' ')).collect();
    let t = t
        .strip_prefix("KES")
        .or_else(|| t.strip_prefix("Ksh"))
        .unwrap_or(&t);
    let (negative, digits) =
        if let Some(inner) = t.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
            (true, inner)
        } else if let Some(rest) = t.strip_prefix('-') {
            (true, rest)
        } else {
            (false, t)
        };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let d = Decimal::from_str_exact(digits).ok()?;
    if d.scale() > 2 || d >= Decimal::from(1_000_000_000_000_i64) {
        return None;
    }
    Some(if negative { -d } else { d })
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// `2026-12-10`, `2026-12-10 09:14:22`, `10/12/2026` (day first), `10-Dec-2026`, `10 Dec 2026`,
/// optionally followed by a time.
pub fn parse_date_time(raw: &str) -> Option<(Date, Option<Time>)> {
    let raw = raw.trim();
    let (date_part, time_part) = match raw.split_once([' ', 'T']) {
        Some((d, t)) if t.contains(':') => (d, Some(t.trim())),
        _ => (raw, None),
    };
    let date = if let Some(d) = iso(date_part) {
        d
    } else {
        let parts: Vec<&str> = date_part.split(['/', '-', ' ', '.']).collect();
        if parts.len() != 3 {
            // `10 Dec 2026` split on the first space above: retry on the whole text.
            let parts: Vec<&str> = raw.split_whitespace().collect();
            if parts.len() >= 3 {
                return day_month_year(parts[0], parts[1], parts[2]).map(|d| {
                    let time = parts.get(3).and_then(|t| clock(t));
                    (d, time)
                });
            }
            return None;
        }
        day_month_year(parts[0], parts[1], parts[2])?
    };
    let time = time_part.and_then(clock);
    Some((date, time))
}

fn iso(text: &str) -> Option<Date> {
    let mut it = text.split('-');
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || y.len() != 4 {
        return None;
    }
    let month = Month::try_from(m.parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(y.parse().ok()?, month, d.parse().ok()?).ok()
}

fn day_month_year(d: &str, m: &str, y: &str) -> Option<Date> {
    let month = match m.parse::<u8>() {
        Ok(n) => Month::try_from(n).ok()?,
        Err(_) => {
            let lower = m.to_lowercase();
            let i = MONTHS.iter().position(|p| lower.starts_with(p))?;
            Month::try_from(u8::try_from(i + 1).ok()?).ok()?
        }
    };
    let mut year: i32 = y.parse().ok()?;
    if y.len() == 2 {
        year += 2000;
    }
    Date::from_calendar_date(year, month, d.parse().ok()?).ok()
}

fn clock(t: &str) -> Option<Time> {
    let mut it = t.split(':');
    let h = it.next()?.parse().ok()?;
    let m = it.next()?.parse().ok()?;
    let s = it
        .next()
        .map(|s| s.split('.').next().unwrap_or("0").parse().ok())
        .unwrap_or(Some(0))?;
    Time::from_hms(h, m, s).ok()
}

/// A Kenyan mobile number as `+2547…`/`+2541…`; `None` when masked or not one.
pub fn phone(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if raw.chars().any(|c| c == 'X' || c == 'x' || c == '*') {
        return None;
    }
    let national = if let Some(rest) = digits.strip_prefix("254") {
        rest.to_owned()
    } else if let Some(rest) = digits.strip_prefix('0') {
        rest.to_owned()
    } else {
        digits
    };
    (national.len() == 9 && matches!(national.as_bytes()[0], b'7' | b'1'))
        .then(|| format!("+254{national}"))
}

/// `254712000412 - AMINA HASSAN` → the phone and the name.
fn party(text: &str) -> (Option<String>, Option<String>) {
    match text.split_once(" - ") {
        Some((number, name)) => (
            phone(number),
            Some(name.trim().to_owned()).filter(|n| !n.is_empty()),
        ),
        None if text.chars().any(|c| c.is_ascii_digit()) => (phone(text), None),
        None => (None, Some(text.trim().to_owned())),
    }
}

/// `Pay Bill from 254712000412 - AMINA HASSAN Acc. CUS-00118` → the phone and the name.
fn party_in_details(details: &str) -> (Option<String>, Option<String>) {
    let Some(rest) = details.split_once("from ").map(|(_, r)| r) else {
        return (None, None);
    };
    let rest = rest.split(" Acc.").next().unwrap_or(rest);
    party(rest)
}

fn account_in_details(details: &str) -> Option<String> {
    details
        .split_once("Acc.")
        .map(|(_, a)| a.trim().to_owned())
        .filter(|a| !a.is_empty())
}

/// The key customer codes compare on: letters and digits, upper case (`cus 00087` → `CUS00087`).
pub fn code_key(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// A number after `prefix` in free text (`CUS-00087`, `CHQ 004512`), with its digits.
pub fn number_after(text: &str, prefix: &str) -> Option<String> {
    let upper = text.to_uppercase();
    let mut from = 0;
    while let Some(at) = upper[from..].find(prefix) {
        let start = from + at + prefix.len();
        let digits: String = upper[start..]
            .chars()
            .skip_while(|c| matches!(c, ' ' | '-' | '.' | '#' | ':'))
            .take_while(char::is_ascii_digit)
            .collect();
        if !digits.is_empty() {
            return Some(digits);
        }
        from = start;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, time};

    fn rows(text: &str) -> Vec<(usize, Vec<String>)> {
        csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(text.as_bytes())
            .records()
            .enumerate()
            .map(|(i, r)| {
                (
                    i + 1,
                    r.unwrap().iter().map(|c| c.trim().to_owned()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn reads_the_mpesa_sample() {
        let file =
            include_str!("../../../tests/fixtures/statements/mpesa-statement-07-dec-2026.csv");
        let read = read_statement(rows(file)).unwrap();
        assert_eq!(read.lines.len(), 5, "{read:?}");
        let first = &read.lines[0];
        assert_eq!(first.reference, "QL3M8XYZ1A");
        assert_eq!(first.date, date!(2026 - 12 - 07));
        assert_eq!(first.time, Some(time!(09:14:22)));
        assert_eq!(first.amount.to_string(), "30000.00");
        assert_eq!(first.phone.as_deref(), Some("+254712000412"));
        assert_eq!(first.payer_name.as_deref(), Some("AMINA HASSAN"));
        assert_eq!(first.account_ref.as_deref(), Some("CUS-00118"));
        // The paybill charge is money out.
        assert_eq!(read.lines[3].amount.to_string(), "-33.00");
        // The failed one is left out, with why.
        assert_eq!(read.skipped.len(), 1);
        assert!(read.skipped[0].reason.contains("Failed"));
    }

    #[test]
    fn reads_the_bank_sample() {
        let file = include_str!("../../../tests/fixtures/statements/kcb-4417-05-07-dec-2026.csv");
        let read = read_statement(rows(file)).unwrap();
        assert_eq!(read.lines.len(), 4);
        assert_eq!(read.lines[0].date, date!(2026 - 12 - 07));
        assert_eq!(read.lines[0].amount.to_string(), "10000.00");
        assert_eq!(read.lines[2].amount.to_string(), "-9500.00");
        assert_eq!(
            read.lines[2].details.as_deref(),
            Some("CHQ 004512 RETURNED UNPAID REFER TO DRAWER")
        );
        assert_eq!(read.lines[0].phone, None);
    }

    #[test]
    fn refuses_a_file_without_a_header() {
        assert!(read_statement(rows("a,b\n1,2\n")).is_err());
    }

    #[test]
    fn dates_amounts_phones_and_codes() {
        assert_eq!(
            parse_date_time("10/12/2026").unwrap().0,
            date!(2026 - 12 - 10)
        );
        assert_eq!(
            parse_date_time("10-Dec-2026").unwrap().0,
            date!(2026 - 12 - 10)
        );
        assert_eq!(
            parse_date_time("10 Dec 2026").unwrap().0,
            date!(2026 - 12 - 10)
        );
        assert_eq!(
            parse_date_time("2026-12-10T08:00:00").unwrap().1,
            Some(time!(08:00))
        );
        assert!(parse_date_time("31/02/2026").is_none());
        assert_eq!(amount("(350.00)").unwrap().to_string(), "-350.00");
        assert_eq!(amount("KES 1,200").unwrap().to_string(), "1200");
        assert!(amount("1.234").is_none());
        assert!(amount("abc").is_none());
        assert_eq!(phone("0712 345 678").as_deref(), Some("+254712345678"));
        assert_eq!(phone("2547XXXXX412"), None);
        assert_eq!(code_key("cus 00087"), "CUS00087");
        assert_eq!(
            number_after("UHURU CLINIC PAYMENT CUS-00087", "CUS").as_deref(),
            Some("00087")
        );
        assert_eq!(
            number_after("CHQ 004512 RETURNED", "CHQ").as_deref(),
            Some("004512")
        );
        assert_eq!(number_after("CUSTOMER", "CUS"), None);
    }
}
