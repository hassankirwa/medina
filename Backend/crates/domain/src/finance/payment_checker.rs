//! The payment checker (plan `finance-revision` 5A): reading payment messages. Pure rules only.
//!
//! Two kinds of message reach Medina, and they are not equal (5A.2):
//!
//! - the notice Medina's own phone **received** for a till or bank account: proof, read with the
//!   patterns finance keeps on the server ([`Pattern`]). No receiving pattern is written here:
//!   they must come from real messages, not guesses (5A.5);
//! - the message on the **customer's** phone, which a seller may paste: never proof, only a way
//!   to read out the code ([`parse_customer_message`]).
//!
//! The account balance is removed from every message before it is kept ([`redact`]).

use regex::Regex;
use std::sync::LazyLock;
use time::{Date, Month, PrimitiveDateTime, Time};

use crate::finance::money::Money;

/// A phone silent this long during the branch's opening hours raises a warning (5A.3.5).
pub const SILENT_MINUTES: i64 = 10;
/// Wrong codes in a row before a seller is stopped and the head of branch is told (5A.4.4).
pub const MAX_WRONG_CODES: i64 = 5;
/// Longest message text accepted from a phone.
pub const MAX_MESSAGE_CHARS: usize = 1000;

/// An M-Pesa transaction code: 10 letters and digits, upper case, at least one letter.
pub fn mpesa_code(raw: &str) -> Option<String> {
    let code = raw.trim().to_ascii_uppercase();
    (code.len() == 10
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && code.bytes().any(|b| b.is_ascii_uppercase()))
    .then_some(code)
}

/// `2,040.00` → 2040.00. Commas between thousands only; two decimals at most.
pub fn amount(raw: &str) -> Option<Money> {
    let plain: String = raw.trim().chars().filter(|c| *c != ',').collect();
    Money::parse("amount", &plain).ok().filter(|m| !m.is_zero())
}

/// How a pattern's date is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateOrder {
    /// `6/10/26` is 6 October 2026 (Safaricom's messages).
    DayMonthYear,
    MonthDayYear,
    YearMonthDay,
}

impl DateOrder {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "dmy" => Some(Self::DayMonthYear),
            "mdy" => Some(Self::MonthDayYear),
            "ymd" => Some(Self::YearMonthDay),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::DayMonthYear => "dmy",
            Self::MonthDayYear => "mdy",
            Self::YearMonthDay => "ymd",
        }
    }
}

/// `6/10/26` (or with `-` or `.`), two- or four-digit year.
pub fn date(raw: &str, order: DateOrder) -> Option<Date> {
    let parts: Vec<i32> = raw
        .trim()
        .split(['/', '-', '.'])
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let [a, b, c] = parts[..] else { return None };
    let (y, m, d) = match order {
        DateOrder::DayMonthYear => (c, b, a),
        DateOrder::MonthDayYear => (c, a, b),
        DateOrder::YearMonthDay => (a, b, c),
    };
    let year = if y < 100 { 2000 + y } else { y };
    let month = Month::try_from(u8::try_from(m).ok()?).ok()?;
    Date::from_calendar_date(year, month, u8::try_from(d).ok()?).ok()
}

/// `10:29 AM`, `10:29 pm` or `22:29`.
pub fn time_of_day(raw: &str) -> Option<Time> {
    let text = raw.trim().to_ascii_uppercase();
    let (clock, half) = match text.strip_suffix("AM").or_else(|| text.strip_suffix("PM")) {
        Some(c) => (c.trim(), Some(text.ends_with("PM"))),
        None => (text.as_str(), None),
    };
    let (h, m) = clock.split_once(':')?;
    let (mut h, m): (u8, u8) = (h.parse().ok()?, m.get(..2)?.parse().ok()?);
    match half {
        Some(pm) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            h %= 12;
            if pm {
                h += 12;
            }
        }
        None if h > 23 => return None,
        None => {}
    }
    Time::from_hms(h, m, 0).ok()
}

/// What a message said about one payment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadPayment {
    pub code: Option<String>,
    pub amount: Money,
    pub account: Option<String>,
    /// When the message says it happened (the phone's own time if it does not).
    pub at: Option<PrimitiveDateTime>,
    pub payer: Option<String>,
}

/// A receiving pattern finance keeps on the server (5A.3.7): a regular expression with named
/// groups. `amount` is required; `code`, `account`, `date`, `time` and `payer` are read when
/// present.
#[derive(Debug, Clone)]
pub struct Pattern {
    regex: Regex,
    order: DateOrder,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PatternError(pub String);

const GROUPS: [&str; 6] = ["code", "amount", "account", "date", "time", "payer"];

impl Pattern {
    pub fn new(regex: &str, order: DateOrder) -> Result<Self, PatternError> {
        if regex.trim().is_empty() || regex.len() > 2000 {
            return Err(PatternError("write a pattern of 1-2000 characters".into()));
        }
        let regex =
            Regex::new(regex).map_err(|e| PatternError(format!("is not a valid pattern: {e}")))?;
        let names: Vec<&str> = regex.capture_names().flatten().collect();
        if !names.contains(&"amount") {
            return Err(PatternError(
                "needs a group named amount: (?P<amount>…)".into(),
            ));
        }
        if let Some(other) = names.iter().find(|n| !GROUPS.contains(n)) {
            return Err(PatternError(format!(
                "group {other} is not one Medina reads ({})",
                GROUPS.join(", ")
            )));
        }
        Ok(Self { regex, order })
    }

    /// The payment, if the whole pattern matches and its amount and code are well formed.
    pub fn read(&self, text: &str) -> Option<ReadPayment> {
        let caps = self.regex.captures(text)?;
        let get = |n: &str| {
            caps.name(n)
                .map(|m| m.as_str().trim().to_owned())
                .filter(|s| !s.is_empty())
        };
        let amount = amount(&get("amount")?)?;
        let code = match get("code") {
            Some(c) => Some(mpesa_code(&c)?),
            None => None,
        };
        let day = get("date").and_then(|d| date(&d, self.order));
        let at = match (day, get("time").and_then(|t| time_of_day(&t))) {
            (Some(d), Some(t)) => Some(PrimitiveDateTime::new(d, t)),
            (Some(d), None) => Some(PrimitiveDateTime::new(d, Time::MIDNIGHT)),
            _ => None,
        };
        Some(ReadPayment {
            code,
            amount,
            account: get("account"),
            at,
            payer: get("payer").map(|p| p.chars().take(200).collect()),
        })
    }
}

static CUSTOMER: LazyLock<Regex> = LazyLock::new(|| {
    // Plan 5A.5, tested on the owner's sample (a customer's message for the Gulf paybill).
    #[allow(clippy::unwrap_used)]
    Regex::new(
        r"^([A-Z0-9]{10}) Confirmed\.\s*Ksh([\d,]+\.\d{2}) (?:sent|paid) to (.+?)(?: for account (\S+))?\.? on (\d{1,2}/\d{1,2}/\d{2}) at (\d{1,2}:\d{2} [AP]M)",
    )
    .unwrap()
});

/// What a customer's own message says (5A.4.1): read only to pick out the code, amount and
/// account. It proves nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerMessage {
    pub code: String,
    pub amount: Money,
    pub paid_to: String,
    pub account: Option<String>,
    pub at: PrimitiveDateTime,
}

pub fn parse_customer_message(text: &str) -> Option<CustomerMessage> {
    let caps = CUSTOMER.captures(text.trim())?;
    let day = date(caps.get(5)?.as_str(), DateOrder::DayMonthYear)?;
    let clock = time_of_day(caps.get(6)?.as_str())?;
    Some(CustomerMessage {
        code: mpesa_code(caps.get(1)?.as_str())?,
        amount: amount(caps.get(2)?.as_str())?,
        paid_to: caps.get(3)?.as_str().trim().to_owned(),
        account: caps
            .get(4)
            .map(|m| m.as_str().trim_end_matches('.').to_owned()),
        at: PrimitiveDateTime::new(day, clock),
    })
}

/// The code a seller typed, or the code in a customer's message they pasted.
pub fn code_from_input(raw: &str) -> Option<(String, Option<CustomerMessage>)> {
    if let Some(m) = parse_customer_message(raw) {
        return Some((m.code.clone(), Some(m)));
    }
    mpesa_code(raw).map(|c| (c, None))
}

static BALANCE: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::unwrap_used)]
    Regex::new(
        r"(?i)(?:new\s+)?(?:m-?pesa\s+|account\s+|available\s+|a/c\s+|acc\.?\s+)?bal(?:ance)?\.?\s*(?:is|:|was)?\s*(?:ksh\.?|kes)?\s*-?[\d,]+(?:\.\d{1,2})?",
    )
    .unwrap()
});

/// The message with any account balance removed (5A.3.3), and cut to the longest kept.
pub fn redact(text: &str) -> String {
    let cleaned = BALANCE.replace_all(text, "[balance removed]");
    cleaned.chars().take(MAX_MESSAGE_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "QA00TEST01 Confirmed. Ksh2,040.00 sent to Gulf African Bank-Paybill for account 0900364801 on 6/10/26 at 10:29 AM New M-PESA balance is Ksh1,234.56. Transaction cost, Ksh0.00.";

    #[test]
    fn reads_the_owners_sample_as_a_customer_message() {
        let m = parse_customer_message(SAMPLE).expect("read");
        assert_eq!(m.code, "QA00TEST01");
        assert_eq!(m.amount.to_string(), "2040.00");
        assert_eq!(m.paid_to, "Gulf African Bank-Paybill");
        assert_eq!(m.account.as_deref(), Some("0900364801"));
        assert_eq!(m.at.date().to_string(), "2026-10-06", "day/month/year");
        assert_eq!(m.at.time().to_string(), "10:29:00.0");
        assert_eq!(
            code_from_input(" qa00test01 ").map(|c| c.0).as_deref(),
            Some("QA00TEST01")
        );
        assert!(code_from_input("hello").is_none());
    }

    #[test]
    fn removes_balances() {
        let out = redact(SAMPLE);
        assert!(!out.contains("1,234.56"), "{out}");
        assert!(out.contains("Ksh2,040.00"), "{out}");
        assert!(!redact("Account bal: KES 55,000.00 as at today").contains("55,000"));
    }

    #[test]
    fn a_server_pattern_reads_named_groups() {
        let p = Pattern::new(
            r"^(?P<code>[A-Z0-9]{10}) Confirmed\. Ksh(?P<amount>[\d,]+\.\d{2}) received from (?P<payer>.+?) on (?P<date>\d{1,2}/\d{1,2}/\d{2}) at (?P<time>\d{1,2}:\d{2} [AP]M)",
            DateOrder::DayMonthYear,
        )
        .expect("pattern");
        let r = p
            .read("QB11TEST02 Confirmed. Ksh500.00 received from JANE DOE 0712xxx on 7/10/26 at 1:05 PM")
            .expect("read");
        assert_eq!(r.code.as_deref(), Some("QB11TEST02"));
        assert_eq!(r.amount.to_string(), "500.00");
        assert_eq!(r.payer.as_deref(), Some("JANE DOE 0712xxx"));
        assert_eq!(
            r.at.map(|t| t.to_string()).as_deref(),
            Some("2026-10-07 13:05:00.0")
        );
        assert!(p.read("something else").is_none());
        assert!(
            Pattern::new("(?P<code>x)", DateOrder::DayMonthYear).is_err(),
            "no amount"
        );
        assert!(Pattern::new("(?P<amount>x)(?P<pin>y)", DateOrder::DayMonthYear).is_err());
        assert!(Pattern::new("(", DateOrder::DayMonthYear).is_err());
    }

    #[test]
    fn codes_amounts_and_times() {
        assert_eq!(mpesa_code("1234567890"), None, "needs a letter");
        assert_eq!(amount("0.00"), None);
        assert_eq!(amount("1,000"), amount("1000.00"));
        assert_eq!(time_of_day("12:05 AM"), Time::from_hms(0, 5, 0).ok());
        assert_eq!(time_of_day("12:05 PM"), Time::from_hms(12, 5, 0).ok());
        assert_eq!(
            date("2026-10-06", DateOrder::YearMonthDay),
            date("6/10/26", DateOrder::DayMonthYear)
        );
    }
}
