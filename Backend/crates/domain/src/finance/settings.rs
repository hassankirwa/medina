//! Finance's governed settings (plan `finance` phase 3; ADR 0007, ADR 0017): Medina's accounts
//! mapped to the accounting package's codes (A3, key `finance_accounts`) and the tax codes with
//! dated rates (A4, key `finance_tax`). Rates are never written in code: until the accountant
//! confirms them (BD-05) the values are proposals, and a document uses the rate in force on its
//! own date.
//!
//! Each value is stored as its canonical input (strings and arrays), so it reads back exactly.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::Date;

use crate::catalogue::catalogue_enum;
use crate::settings::{HUNDRED, SettingsError, invalid, percent};

/// Most accounts or tax codes one value holds.
pub const MAX_ROWS: usize = 500;
/// Most dated rates one tax code keeps.
pub const MAX_RATES: usize = 50;

fn account_code(field: &str, raw: &str) -> Result<String, SettingsError> {
    let t = raw.trim();
    let ok = (1..=30).contains(&t.len())
        && t.starts_with(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit())
        && t.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || "._-".contains(c));
    if ok {
        Ok(t.to_owned())
    } else {
        Err(invalid(
            field,
            "must be an account code: upper-case letters, digits, . _ -, at most 30",
        ))
    }
}

fn package_code(field: &str, raw: &str) -> Result<String, SettingsError> {
    let t = raw.trim();
    let ok = (1..=30).contains(&t.len())
        && t.starts_with(|c: char| c.is_ascii_alphanumeric())
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c));
    if ok {
        Ok(t.to_owned())
    } else {
        Err(invalid(
            field,
            "must be the package's code: letters, digits, . _ - /, at most 30",
        ))
    }
}

fn text(field: &str, raw: &str, max: usize) -> Result<String, SettingsError> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > max {
        return Err(invalid(
            field,
            format!("is required, at most {max} characters"),
        ));
    }
    Ok(t.to_owned())
}

fn iso_date(field: &str, raw: &str) -> Result<Date, SettingsError> {
    let bad = || invalid(field, "must be a date, YYYY-MM-DD");
    let t = raw.trim();
    let parts: Vec<&str> = t.split('-').collect();
    let [y, m, d] = parts.as_slice() else {
        return Err(bad());
    };
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return Err(bad());
    }
    let month = m
        .parse::<u8>()
        .ok()
        .and_then(|m| time::Month::try_from(m).ok())
        .ok_or_else(bad)?;
    Date::from_calendar_date(
        y.parse().map_err(|_| bad())?,
        month,
        d.parse().map_err(|_| bad())?,
    )
    .map_err(|_| bad())
}

// ---------- A3: account mapping ----------

/// One Medina account and the package's code for it, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappedAccountInput {
    pub account_code: String,
    pub package_code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountMappingInput {
    pub accounts: Vec<MappedAccountInput>,
}

/// Medina's accounts mapped to the package's codes. An account left out has no code yet and
/// cannot be exported (phase 9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountMapping {
    pub accounts: Vec<MappedAccountInput>,
}

impl AccountMapping {
    /// Every row checked; all errors at once, each named `{prefix}accounts[i].{field}`.
    /// Whether each account exists is checked against the chart by the caller.
    pub fn parse(prefix: &str, input: &AccountMappingInput) -> Result<Self, Vec<SettingsError>> {
        let mut errors = Vec::new();
        if input.accounts.is_empty() || input.accounts.len() > MAX_ROWS {
            errors.push(invalid(
                format!("{prefix}accounts"),
                format!("maps 1 to {MAX_ROWS} accounts"),
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut accounts = Vec::new();
        for (i, row) in input.accounts.iter().enumerate() {
            let at = |f: &str| format!("{prefix}accounts[{i}].{f}");
            let code = account_code(&at("account_code"), &row.account_code)
                .map_err(|e| errors.push(e))
                .ok();
            let package = package_code(&at("package_code"), &row.package_code)
                .map_err(|e| errors.push(e))
                .ok();
            if let Some(c) = &code
                && !seen.insert(c.clone())
            {
                errors.push(invalid(at("account_code"), "is mapped twice"));
            }
            if let (Some(account_code), Some(package_code)) = (code, package) {
                accounts.push(MappedAccountInput {
                    account_code,
                    package_code,
                });
            }
        }
        if errors.is_empty() {
            accounts.sort_by(|a, b| a.account_code.cmp(&b.account_code));
            Ok(Self { accounts })
        } else {
            Err(errors)
        }
    }

    /// The canonical value, as stored.
    pub fn to_input(&self) -> AccountMappingInput {
        AccountMappingInput {
            accounts: self.accounts.clone(),
        }
    }

    pub fn package_code(&self, account_code: &str) -> Option<&str> {
        self.accounts
            .iter()
            .find(|a| a.account_code == account_code)
            .map(|a| a.package_code.as_str())
    }
}

// ---------- A4: tax codes ----------

catalogue_enum!(
    /// What a tax code is.
    TaxKind, "kind" {
        VatStandard => "vat_standard",
        VatZero => "vat_zero",
        VatExempt => "vat_exempt",
        WithholdingVat => "withholding_vat",
    }
);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxRateInput {
    /// Percent, such as "16" or "2".
    pub rate: String,
    /// `YYYY-MM-DD`: documents dated from this day use this rate.
    pub valid_from: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxCodeInput {
    pub code: String,
    pub name: String,
    pub kind: String,
    /// Oldest first; none for an exempt code.
    pub rates: Vec<TaxRateInput>,
    /// Where the tax posts: VAT output, or the VAT withheld by customers.
    pub account_code: Option<String>,
    /// VAT input on purchases, for standard-rated codes.
    pub input_account_code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxSettingsInput {
    pub codes: Vec<TaxCodeInput>,
    pub kra_pin: Option<String>,
    pub registered_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaxRate {
    /// Percent, at most 2 places.
    pub rate: Decimal,
    pub valid_from: Date,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxCode {
    pub code: String,
    pub name: String,
    pub kind: TaxKind,
    pub rates: Vec<TaxRate>,
    pub account_code: Option<String>,
    pub input_account_code: Option<String>,
}

impl TaxCode {
    /// The rate in force on `date`: the latest that starts on or before it. `None` for an
    /// exempt code, or before its first rate.
    pub fn rate_on(&self, date: Date) -> Option<Decimal> {
        self.rates
            .iter()
            .rev()
            .find(|r| r.valid_from <= date)
            .map(|r| r.rate)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxSettings {
    pub codes: Vec<TaxCode>,
    pub kra_pin: Option<String>,
    pub registered_name: Option<String>,
}

impl TaxSettings {
    /// Every code checked; all errors at once, each named `{prefix}codes[i].{field}`.
    /// Whether each account exists and is a tax account is checked by the caller.
    pub fn parse(prefix: &str, input: &TaxSettingsInput) -> Result<Self, Vec<SettingsError>> {
        let mut errors = Vec::new();
        if input.codes.is_empty() || input.codes.len() > MAX_ROWS {
            errors.push(invalid(
                format!("{prefix}codes"),
                format!("holds 1 to {MAX_ROWS} tax codes"),
            ));
        }
        let kra_pin = input
            .kra_pin
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .and_then(|p| {
                let p = p.to_ascii_uppercase();
                let b = p.as_bytes();
                let ok = b.len() == 11
                    && b[0].is_ascii_uppercase()
                    && b[1..10].iter().all(u8::is_ascii_digit)
                    && b[10].is_ascii_uppercase();
                if ok {
                    Some(p)
                } else {
                    errors.push(invalid(
                        format!("{prefix}kra_pin"),
                        "must be a KRA PIN: a letter, 9 digits and a letter",
                    ));
                    None
                }
            });
        let registered_name = input
            .registered_name
            .as_deref()
            .filter(|n| !n.trim().is_empty())
            .and_then(|n| {
                text(&format!("{prefix}registered_name"), n, 200)
                    .map_err(|e| errors.push(e))
                    .ok()
            });
        let mut seen = std::collections::BTreeSet::new();
        let mut codes = Vec::new();
        for (i, row) in input.codes.iter().enumerate() {
            let at = |f: &str| format!("{prefix}codes[{i}].{f}");
            let mut take = |r: Result<String, SettingsError>| r.map_err(|e| errors.push(e)).ok();
            let code = take(tax_code(&at("code"), &row.code));
            let name = take(text(&at("name"), &row.name, 120));
            let account = row
                .account_code
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .and_then(|c| take(account_code(&at("account_code"), c)));
            let input_account = row
                .input_account_code
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .and_then(|c| take(account_code(&at("input_account_code"), c)));
            let kind = row
                .kind
                .trim()
                .parse::<TaxKind>()
                .map_err(|_| {
                    errors.push(invalid(
                        at("kind"),
                        "must be one of: vat_standard, vat_zero, vat_exempt, withholding_vat",
                    ))
                })
                .ok();
            if let Some(c) = &code
                && !seen.insert(c.clone())
            {
                errors.push(invalid(at("code"), "is used twice"));
            }
            let rates = parse_rates(&at("rates"), &row.rates, kind, &mut errors);
            if let Some(kind) = kind {
                let needs_account = kind != TaxKind::VatExempt;
                if needs_account && account.is_none() && row.account_code.is_none() {
                    errors.push(invalid(
                        at("account_code"),
                        "is required: where the tax posts",
                    ));
                }
                if !needs_account && account.is_some() {
                    errors.push(invalid(at("account_code"), "is not used by an exempt code"));
                }
                if kind != TaxKind::VatStandard && input_account.is_some() {
                    errors.push(invalid(
                        at("input_account_code"),
                        "is used by standard-rated codes only",
                    ));
                }
            }
            if let (Some(code), Some(name), Some(kind), Some(rates)) = (code, name, kind, rates) {
                codes.push(TaxCode {
                    code,
                    name,
                    kind,
                    rates,
                    account_code: account,
                    input_account_code: input_account,
                });
            }
        }
        if errors.is_empty() {
            Ok(Self {
                codes,
                kra_pin,
                registered_name,
            })
        } else {
            Err(errors)
        }
    }

    /// The canonical value, as stored.
    pub fn to_input(&self) -> TaxSettingsInput {
        TaxSettingsInput {
            codes: self
                .codes
                .iter()
                .map(|c| TaxCodeInput {
                    code: c.code.clone(),
                    name: c.name.clone(),
                    kind: c.kind.as_str().to_owned(),
                    rates: c
                        .rates
                        .iter()
                        .map(|r| TaxRateInput {
                            rate: r.rate.normalize().to_string(),
                            valid_from: r.valid_from.to_string(),
                        })
                        .collect(),
                    account_code: c.account_code.clone(),
                    input_account_code: c.input_account_code.clone(),
                })
                .collect(),
            kra_pin: self.kra_pin.clone(),
            registered_name: self.registered_name.clone(),
        }
    }

    pub fn code(&self, code: &str) -> Option<&TaxCode> {
        self.codes.iter().find(|c| c.code == code)
    }

    /// Every account code the value names, with the field that names it.
    pub fn accounts(&self) -> Vec<(String, &str)> {
        let mut out = Vec::new();
        for (i, c) in self.codes.iter().enumerate() {
            if let Some(a) = &c.account_code {
                out.push((format!("codes[{i}].account_code"), a.as_str()));
            }
            if let Some(a) = &c.input_account_code {
                out.push((format!("codes[{i}].input_account_code"), a.as_str()));
            }
        }
        out
    }
}

pub(crate) fn tax_code(field: &str, raw: &str) -> Result<String, SettingsError> {
    let t = raw.trim();
    let ok = (1..=20).contains(&t.len())
        && t.starts_with(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit())
        && t.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || "_-".contains(c));
    if ok {
        Ok(t.to_owned())
    } else {
        Err(invalid(
            field,
            "must be a tax code: upper-case letters, digits, _ -, at most 20",
        ))
    }
}

fn parse_rates(
    field: &str,
    rows: &[TaxRateInput],
    kind: Option<TaxKind>,
    errors: &mut Vec<SettingsError>,
) -> Option<Vec<TaxRate>> {
    let before = errors.len();
    match kind {
        Some(TaxKind::VatExempt) if !rows.is_empty() => {
            errors.push(invalid(field, "an exempt code has no rate"));
        }
        Some(TaxKind::VatExempt) => return Some(Vec::new()),
        _ if rows.is_empty() || rows.len() > MAX_RATES => {
            errors.push(invalid(
                field,
                format!("needs 1 to {MAX_RATES} dated rates"),
            ));
        }
        _ => {}
    }
    let mut rates: Vec<TaxRate> = Vec::new();
    for (j, r) in rows.iter().enumerate() {
        let at = |f: &str| format!("{field}[{j}].{f}");
        let rate = percent(&at("rate"), &r.rate, HUNDRED, false)
            .map_err(|e| errors.push(e))
            .ok();
        let from = iso_date(&at("valid_from"), &r.valid_from)
            .map_err(|e| errors.push(e))
            .ok();
        if let Some(rate) = rate {
            match kind {
                Some(TaxKind::VatZero) if !rate.is_zero() => {
                    errors.push(invalid(at("rate"), "a zero-rated code's rate is 0"));
                }
                Some(TaxKind::VatStandard | TaxKind::WithholdingVat) if rate.is_zero() => {
                    errors.push(invalid(at("rate"), "must be above 0"));
                }
                _ => {}
            }
        }
        if let (Some(last), Some(from)) = (rates.last(), from)
            && from <= last.valid_from
        {
            errors.push(invalid(
                at("valid_from"),
                "must come after the previous rate's date (oldest first)",
            ));
        }
        if let (Some(rate), Some(valid_from)) = (rate, from) {
            rates.push(TaxRate { rate, valid_from });
        }
    }
    (errors.len() == before).then_some(rates)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(rate: &str, from: &str) -> TaxRateInput {
        TaxRateInput {
            rate: rate.into(),
            valid_from: from.into(),
        }
    }

    fn code(
        code: &str,
        kind: &str,
        rates: Vec<TaxRateInput>,
        account: Option<&str>,
    ) -> TaxCodeInput {
        TaxCodeInput {
            code: code.into(),
            name: format!("{code} name"),
            kind: kind.into(),
            rates,
            account_code: account.map(Into::into),
            input_account_code: None,
        }
    }

    fn sample() -> TaxSettingsInput {
        TaxSettingsInput {
            codes: vec![
                TaxCodeInput {
                    input_account_code: Some("1300".into()),
                    ..code(
                        "S16",
                        "vat_standard",
                        vec![rate("14", "2020-04-01"), rate("16", "2021-01-01")],
                        Some("2200"),
                    )
                },
                code(
                    "Z0",
                    "vat_zero",
                    vec![rate("0", "2020-01-01")],
                    Some("2200"),
                ),
                code("EX", "vat_exempt", vec![], None),
                code(
                    "WHV2",
                    "withholding_vat",
                    vec![rate("2", "2020-01-01")],
                    Some("1150"),
                ),
            ],
            kra_pin: Some("p051234567x".into()),
            registered_name: Some("Medina Remedies Limited".into()),
        }
    }

    fn day(y: i32, m: u8, d: u8) -> Date {
        Date::from_calendar_date(y, time::Month::try_from(m).unwrap(), d).unwrap()
    }

    #[test]
    fn a_document_uses_the_rate_in_force_on_its_date() {
        let tax = TaxSettings::parse("value.", &sample()).expect("valid");
        let s16 = tax.code("S16").unwrap();
        assert_eq!(s16.rate_on(day(2020, 12, 31)), Some(Decimal::from(14)));
        assert_eq!(s16.rate_on(day(2021, 1, 1)), Some(Decimal::from(16)));
        assert_eq!(s16.rate_on(day(2019, 1, 1)), None, "before the first rate");
        assert_eq!(tax.code("EX").unwrap().rate_on(day(2026, 12, 8)), None);
        assert_eq!(tax.kra_pin.as_deref(), Some("P051234567X"));
        let back = TaxSettings::parse("", &tax.to_input()).expect("reads back");
        assert_eq!(back, tax);
    }

    #[test]
    fn tax_codes_are_refused_with_every_reason() {
        let mut bad = sample();
        bad.codes[0].rates = vec![rate("16", "2021-01-01"), rate("14", "2020-04-01")];
        bad.codes[1].rates = vec![rate("16", "2020-01-01")];
        bad.codes[2].rates = vec![rate("0", "2020-01-01")];
        bad.codes[3].account_code = None;
        bad.codes.push(code(
            "S16",
            "vat_standard",
            vec![rate("0", "2020-01-01")],
            Some("2200"),
        ));
        bad.kra_pin = Some("A12345".into());
        let fields: Vec<String> = TaxSettings::parse("value.", &bad)
            .expect_err("refused")
            .into_iter()
            .map(|e| e.field)
            .collect();
        for f in [
            "value.codes[0].rates[1].valid_from",
            "value.codes[1].rates[0].rate",
            "value.codes[2].rates",
            "value.codes[3].account_code",
            "value.codes[4].code",
            "value.codes[4].rates[0].rate",
            "value.kra_pin",
        ] {
            assert!(fields.contains(&f.to_owned()), "{f} in {fields:?}");
        }
    }

    #[test]
    fn accounts_map_once_each_to_a_package_code() {
        let input = AccountMappingInput {
            accounts: vec![
                MappedAccountInput {
                    account_code: "2100".into(),
                    package_code: "2100/AP".into(),
                },
                MappedAccountInput {
                    account_code: "1100".into(),
                    package_code: " 1200 ".into(),
                },
            ],
        };
        let mapping = AccountMapping::parse("value.", &input).expect("valid");
        assert_eq!(mapping.accounts[0].account_code, "1100", "sorted by code");
        assert_eq!(mapping.package_code("1100"), Some("1200"));
        let mut twice = input.clone();
        twice.accounts.push(MappedAccountInput {
            account_code: "1100".into(),
            package_code: "x y".into(),
        });
        let fields: Vec<String> = AccountMapping::parse("value.", &twice)
            .expect_err("refused")
            .into_iter()
            .map(|e| e.field)
            .collect();
        assert_eq!(
            fields,
            [
                "value.accounts[2].package_code",
                "value.accounts[2].account_code"
            ]
        );
        assert!(AccountMapping::parse("", &AccountMappingInput::default()).is_err());
    }
}
