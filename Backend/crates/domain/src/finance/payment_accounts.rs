//! Branch payment accounts (plan `finance-revision` section 5): each selling branch's own
//! Safaricom till and its own Gulf African Bank account under the shared paybill. Each branch's
//! cash till needs no number and is not part of this setting.
//!
//! - A governed setting (`branch_payment_accounts`): finance proposes, a second person
//!   approves (a wrong number sends customers' money to a stranger).
//! - One till and one Gulf account per branch at most; a number is never used by two entries.
//! - A till number is 5 to 7 digits and has no paybill. A Gulf account number is 6 to 20 digits
//!   and is paid through a 5 to 7 digit paybill (`985050` for every Gulf account).
//! - A demo value starts with `DEMO`: it looks like a real entry but cannot receive money, and
//!   is marked wherever it appears.

use serde::{Deserialize, Serialize};
use time::Date;
use uuid::Uuid;

use crate::catalogue::catalogue_enum;
use crate::settings::{SettingsError, invalid};

/// Gulf African Bank's paybill, shared by all its customers: the account number sends the
/// money to the right branch (owner, plan `finance-revision` 5.1).
pub const GULF_PAYBILL: &str = "985050";

/// Nairobi's Gulf account number, confirmed by the owner (plan `finance-revision` 5.1).
pub const NAIROBI_GULF_ACCOUNT: &str = "0900364801";

/// Marks a value that cannot receive money.
pub const DEMO_PREFIX: &str = "DEMO";

catalogue_enum!(
    /// What kind of account a branch is paid into.
    PaymentAccountKind, "kind" {
        // Safaricom Buy Goods: the customer enters the till number and the amount.
        MpesaTill => "mpesa_till",
        // Gulf African Bank through the shared paybill: the customer enters the paybill, then
        // this branch's account number.
        GulfBank => "gulf_bank",
    }
);

impl PaymentAccountKind {
    /// The kind of finance journal the money is posted in.
    pub fn journal_kind(self) -> &'static str {
        match self {
            Self::MpesaTill => "mpesa",
            Self::GulfBank => "bank",
        }
    }

    /// The account a journal kind is paid into: `None` for cash and other kinds.
    pub fn for_journal_kind(kind: &str) -> Option<Self> {
        match kind {
            "mpesa" => Some(Self::MpesaTill),
            "bank" => Some(Self::GulfBank),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MpesaTill => "M-Pesa till",
            Self::GulfBank => "Gulf account",
        }
    }
}

/// One account as proposed and stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaymentAccountInput {
    pub branch_id: Uuid,
    pub kind: String,
    /// The name staff see ("Nakuru till").
    pub label: String,
    /// The till number, or the bank account number.
    pub number: String,
    /// The paybill a bank account is paid through; none for a till.
    #[serde(default)]
    pub paybill: Option<String>,
    pub active: bool,
    /// The first day it takes payments ("2026-12-24").
    pub start_date: String,
}

/// What a proposal carries (and what is stored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct PaymentAccountsInput {
    #[serde(default)]
    pub accounts: Vec<PaymentAccountInput>,
}

/// One checked account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentAccount {
    pub branch_id: Uuid,
    pub kind: PaymentAccountKind,
    pub label: String,
    pub number: String,
    pub paybill: Option<String>,
    pub active: bool,
    pub start_date: Date,
}

impl PaymentAccount {
    /// A demo value: it cannot receive money.
    pub fn is_demo(&self) -> bool {
        self.number.starts_with(DEMO_PREFIX)
    }

    /// What a customer is told to enter ("Till 5123456", "Paybill 985050, account 0900364801").
    pub fn instructions(&self) -> String {
        match (self.kind, &self.paybill) {
            (PaymentAccountKind::GulfBank, Some(p)) => {
                format!("Paybill {p}, account {}", self.number)
            }
            _ => format!("Till {}", self.number),
        }
    }
}

/// The checked setting.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaymentAccounts {
    pub accounts: Vec<PaymentAccount>,
}

/// "2026-12-24".
fn parse_date(raw: &str) -> Option<Date> {
    let mut parts = raw.splitn(3, '-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let month = time::Month::try_from(m.parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(y.parse().ok()?, month, d.parse().ok()?).ok()
}

fn date_text(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

fn digits(value: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
}

/// A demo number: `DEMO`, then up to 26 capital letters, digits or hyphens.
fn demo(value: &str) -> bool {
    value.strip_prefix(DEMO_PREFIX).is_some_and(|rest| {
        rest.len() <= 26
            && rest
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
    })
}

impl PaymentAccounts {
    pub fn parse(prefix: &str, input: &PaymentAccountsInput) -> Result<Self, Vec<SettingsError>> {
        let mut errors = Vec::new();
        let mut accounts = Vec::with_capacity(input.accounts.len());
        for (i, a) in input.accounts.iter().enumerate() {
            let at = |field: &str| format!("{prefix}accounts[{i}].{field}");
            let kind = match a.kind.parse::<PaymentAccountKind>() {
                Ok(k) => Some(k),
                Err(_) => {
                    errors.push(invalid(at("kind"), "must be mpesa_till or gulf_bank"));
                    None
                }
            };
            let label = a.label.trim();
            if label.is_empty() || label.chars().count() > 80 {
                errors.push(invalid(at("label"), "must be 1 to 80 characters"));
            }
            let number = a.number.trim();
            let paybill = a
                .paybill
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty());
            match kind {
                Some(PaymentAccountKind::MpesaTill) => {
                    if !digits(number, 5, 7) && !demo(number) {
                        errors.push(invalid(
                            at("number"),
                            "a till number is 5 to 7 digits (or a DEMO value)",
                        ));
                    }
                    if paybill.is_some() {
                        errors.push(invalid(at("paybill"), "a till has no paybill"));
                    }
                }
                Some(PaymentAccountKind::GulfBank) => {
                    if !digits(number, 6, 20) && !demo(number) {
                        errors.push(invalid(
                            at("number"),
                            "a bank account number is 6 to 20 digits (or a DEMO value)",
                        ));
                    }
                    match paybill {
                        None => {
                            errors.push(invalid(at("paybill"), "is required for a bank account"))
                        }
                        Some(p) if !digits(p, 5, 7) => {
                            errors.push(invalid(at("paybill"), "is 5 to 7 digits"));
                        }
                        Some(_) => {}
                    }
                }
                None => {}
            }
            let start = parse_date(a.start_date.trim());
            if start.is_none() {
                errors.push(invalid(at("start_date"), "must be a date (YYYY-MM-DD)"));
            }
            if let Some(k) = kind
                && accounts
                    .iter()
                    .any(|o: &PaymentAccount| o.branch_id == a.branch_id && o.kind == k)
            {
                errors.push(invalid(
                    at("kind"),
                    format!("the branch already has a {}", k.label()),
                ));
            }
            if let Some(k) = kind
                && accounts
                    .iter()
                    .any(|o: &PaymentAccount| o.kind == k && o.number == number)
            {
                errors.push(invalid(
                    at("number"),
                    "is already another branch's: money would go to the wrong branch",
                ));
            }
            if let (Some(kind), Some(start_date)) = (kind, start) {
                accounts.push(PaymentAccount {
                    branch_id: a.branch_id,
                    kind,
                    label: label.to_owned(),
                    number: number.to_owned(),
                    paybill: paybill.map(str::to_owned),
                    active: a.active,
                    start_date,
                });
            }
        }
        if errors.is_empty() {
            Ok(Self { accounts })
        } else {
            Err(errors)
        }
    }

    pub fn to_input(&self) -> PaymentAccountsInput {
        PaymentAccountsInput {
            accounts: self
                .accounts
                .iter()
                .map(|a| PaymentAccountInput {
                    branch_id: a.branch_id,
                    kind: a.kind.as_str().to_owned(),
                    label: a.label.clone(),
                    number: a.number.clone(),
                    paybill: a.paybill.clone(),
                    active: a.active,
                    start_date: date_text(a.start_date),
                })
                .collect(),
        }
    }

    /// The branch's account of `kind` that takes payments on `on`: active and started. Never
    /// another branch's.
    pub fn taking(
        &self,
        branch: Uuid,
        kind: PaymentAccountKind,
        on: Date,
    ) -> Option<&PaymentAccount> {
        self.accounts
            .iter()
            .find(|a| a.branch_id == branch && a.kind == kind && a.active && a.start_date <= on)
    }

    /// The branch's accounts, as staff at its counter see them.
    pub fn of_branch(&self, branch: Uuid) -> impl Iterator<Item = &PaymentAccount> {
        self.accounts.iter().filter(move |a| a.branch_id == branch)
    }
}

/// A first proposal for these branches: a demo till and a demo Gulf account each, except
/// Nairobi's Gulf account, which the owner confirmed. `branches` are `(id, code, name)`.
pub fn sample(branches: &[(Uuid, String, String)], start_date: Date) -> PaymentAccountsInput {
    let start = date_text(start_date);
    let mut accounts = Vec::with_capacity(branches.len() * 2);
    for (id, code, name) in branches {
        let tag: String = code
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(12)
            .collect::<String>()
            .to_ascii_uppercase();
        let nairobi = name.trim().eq_ignore_ascii_case("nairobi") || code == "NAIROBI";
        accounts.push(PaymentAccountInput {
            branch_id: *id,
            kind: PaymentAccountKind::MpesaTill.as_str().into(),
            label: format!("{} till", name.trim()),
            number: format!("{DEMO_PREFIX}-TILL-{tag}"),
            paybill: None,
            active: true,
            start_date: start.clone(),
        });
        accounts.push(PaymentAccountInput {
            branch_id: *id,
            kind: PaymentAccountKind::GulfBank.as_str().into(),
            label: format!("{} Gulf account", name.trim()),
            number: if nairobi {
                NAIROBI_GULF_ACCOUNT.into()
            } else {
                format!("{DEMO_PREFIX}-GULF-{tag}")
            },
            paybill: Some(GULF_PAYBILL.into()),
            active: true,
            start_date: start.clone(),
        });
    }
    PaymentAccountsInput { accounts }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn branches() -> Vec<(Uuid, String, String)> {
        vec![
            (Uuid::from_u128(1), "MAIN".into(), "Nairobi".into()),
            (Uuid::from_u128(2), "NAKURU".into(), "Nakuru".into()),
        ]
    }

    #[test]
    fn the_sample_is_demo_except_nairobis_gulf_account() {
        let input = sample(&branches(), date!(2026 - 12 - 24));
        let parsed = PaymentAccounts::parse("", &input).expect("the sample is valid");
        assert_eq!(parsed.accounts.len(), 4);
        let real: Vec<_> = parsed.accounts.iter().filter(|a| !a.is_demo()).collect();
        assert_eq!(real.len(), 1);
        assert_eq!(real[0].number, NAIROBI_GULF_ACCOUNT);
        assert_eq!(real[0].paybill.as_deref(), Some(GULF_PAYBILL));
        assert_eq!(real[0].instructions(), "Paybill 985050, account 0900364801");
        assert_eq!(PaymentAccounts::parse("", &parsed.to_input()), Ok(parsed));
    }

    #[test]
    fn a_branch_takes_only_its_own_started_active_account() {
        let input = sample(&branches(), date!(2026 - 12 - 24));
        let parsed = PaymentAccounts::parse("", &input).unwrap();
        let nakuru = Uuid::from_u128(2);
        let till = parsed
            .taking(nakuru, PaymentAccountKind::MpesaTill, date!(2026 - 12 - 24))
            .unwrap();
        assert_eq!(till.number, "DEMO-TILL-NAKURU");
        assert!(
            parsed
                .taking(nakuru, PaymentAccountKind::MpesaTill, date!(2026 - 12 - 23))
                .is_none(),
            "not before its start date"
        );
        assert!(
            parsed
                .taking(
                    Uuid::from_u128(3),
                    PaymentAccountKind::MpesaTill,
                    date!(2027 - 01 - 01)
                )
                .is_none(),
            "no other branch's account"
        );
        let mut off = input.clone();
        off.accounts[2].active = false;
        let off = PaymentAccounts::parse("", &off).unwrap();
        assert!(
            off.taking(nakuru, PaymentAccountKind::MpesaTill, date!(2027 - 01 - 01))
                .is_none()
        );
    }

    #[test]
    fn bad_numbers_and_shared_numbers_are_refused() {
        let b = Uuid::from_u128(1);
        let c = Uuid::from_u128(2);
        let till = |branch, number: &str, paybill: Option<&str>| PaymentAccountInput {
            branch_id: branch,
            kind: "mpesa_till".into(),
            label: "Till".into(),
            number: number.into(),
            paybill: paybill.map(Into::into),
            active: true,
            start_date: "2026-12-24".into(),
        };
        let gulf = |branch, number: &str, paybill: Option<&str>| PaymentAccountInput {
            kind: "gulf_bank".into(),
            ..till(branch, number, paybill)
        };
        let errors = |accounts| {
            PaymentAccounts::parse("value.", &PaymentAccountsInput { accounts })
                .unwrap_err()
                .into_iter()
                .map(|e| e.field)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            errors(vec![till(b, "12a45", None)]),
            ["value.accounts[0].number"]
        );
        assert_eq!(
            errors(vec![till(b, "123456", Some("985050"))]),
            ["value.accounts[0].paybill"]
        );
        assert_eq!(
            errors(vec![gulf(b, "0900364801", None)]),
            ["value.accounts[0].paybill"]
        );
        assert_eq!(
            errors(vec![till(b, "123456", None), till(c, "123456", None)]),
            ["value.accounts[1].number"],
            "one till for two branches"
        );
        assert_eq!(
            errors(vec![till(b, "123456", None), till(b, "654321", None)]),
            ["value.accounts[1].kind"],
            "two tills for one branch"
        );
        assert_eq!(
            errors(vec![till(b, "demo-1", None)]),
            ["value.accounts[0].number"]
        );
        assert!(
            PaymentAccounts::parse(
                "",
                &PaymentAccountsInput {
                    accounts: vec![
                        till(b, "123456", None),
                        gulf(b, "0900364801", Some("985050"))
                    ]
                }
            )
            .is_ok()
        );
    }
}
