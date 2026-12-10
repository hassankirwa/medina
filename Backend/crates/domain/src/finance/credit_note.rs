//! Credit notes against an issued sales invoice (plan `finance` phase 7.5, rule 8, gate Q2).
//!
//! - Reasons: a price correction (an amount off a line, no units), damage or a short delivery
//!   (units off a line, valued at the invoice's price).
//! - Each line keeps its invoice line's tax code and rate; VAT rounds per line to cents, half
//!   away from zero.
//! - Posting: Sales credits (4090) debited with the net per tax code, VAT output debited per
//!   tax code, Receivables credited with the gross for the customer.

use std::collections::BTreeMap;

use crate::shared::amount::Decimal;

use super::bill::cents;
use super::entry::{LineDraft, Partner, Side};
use super::invoice::InvoiceError;
use super::money::Money;
use super::settings::{TaxKind, TaxSettings};
use crate::catalogue::catalogue_enum;
use crate::shared::ids::{CustomerId, FinanceAccountId};

/// Most lines one credit note holds.
pub const MAX_LINES: usize = 500;

catalogue_enum!(
    /// Why a customer is credited.
    CreditReason, "reason" {
        PriceCorrection => "price_correction",
        Damage => "damage",
        ShortDelivery => "short_delivery",
    }
);

catalogue_enum!(
    /// Where a credit note is in its life.
    CreditNoteStatus, "status" {
        Draft => "draft",
        AwaitingApproval => "awaiting_approval",
        SentBack => "sent_back",
        Posted => "posted",
        Cancelled => "cancelled",
    }
);

impl CreditReason {
    /// Damage and short delivery credit units; a price correction credits an amount.
    pub fn credits_units(self) -> bool {
        !matches!(self, Self::PriceCorrection)
    }
}

impl CreditNoteStatus {
    /// Lines and the note can still be edited.
    pub fn editable(self) -> bool {
        matches!(self, Self::Draft | Self::SentBack)
    }
}

/// What a credit line asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreditAsk {
    /// Units, for damage or short delivery.
    pub quantity: Option<i64>,
    /// The VAT-exclusive amount, for a price correction.
    pub net: Option<Money>,
}

/// The invoice line credited, as invoiced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvoicedLine {
    pub quantity: i64,
    pub unit_price: Decimal,
    pub net: Money,
    pub rate: Option<Decimal>,
}

/// A credit line's figures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreditFigures {
    pub quantity: i64,
    pub net: Money,
    pub vat: Money,
    pub gross: Money,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CreditError {
    #[error("damage and short delivery credit units: give a quantity above 0 and no amount")]
    UnitsExpected,
    #[error("a price correction credits an amount: give an amount above 0 and no quantity")]
    AmountExpected,
    #[error("the amount is too large")]
    TooLarge,
}

fn money(value: Decimal) -> Result<Money, CreditError> {
    Money::from_decimal("amount", value).map_err(|_| CreditError::TooLarge)
}

/// The line's quantity, net, VAT and gross. Whether it passes what is left to credit is the
/// store's check (it sees the other notes).
pub fn figures(
    reason: CreditReason,
    ask: CreditAsk,
    invoiced: InvoicedLine,
) -> Result<CreditFigures, CreditError> {
    let (quantity, net) = if reason.credits_units() {
        match ask {
            CreditAsk {
                quantity: Some(q),
                net: None,
            } if q > 0 => {
                let net = Decimal::from(q)
                    .checked_mul(invoiced.unit_price)
                    .ok_or(CreditError::TooLarge)?;
                (q, cents(net))
            }
            _ => return Err(CreditError::UnitsExpected),
        }
    } else {
        match ask {
            CreditAsk {
                quantity: None | Some(0),
                net: Some(n),
            } if !n.is_zero() => (0, n.as_decimal()),
            _ => return Err(CreditError::AmountExpected),
        }
    };
    let vat = cents(
        invoiced
            .rate
            .map_or(Decimal::ZERO, |r| net * r / Decimal::ONE_HUNDRED),
    );
    Ok(CreditFigures {
        quantity,
        net: money(net)?,
        vat: money(vat)?,
        gross: money(net + vat)?,
    })
}

/// One credited line as posted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditedLine {
    pub tax_code: String,
    pub kind: TaxKind,
    pub net: Money,
    pub vat: Money,
}

/// The accounts a credit note posts to.
#[derive(Debug, Clone)]
pub struct CreditAccounts {
    pub receivables: FinanceAccountId,
    /// 4090 Sales credits.
    pub sales_credits: FinanceAccountId,
    /// Every active account by code (for each tax code's VAT output account).
    pub chart: BTreeMap<String, FinanceAccountId>,
}

/// The posting entry's lines: Sales credits and VAT output debited per tax code, Receivables
/// credited with the gross for the customer.
pub fn entry_lines(
    lines: &[CreditedLine],
    tax: &TaxSettings,
    accounts: &CreditAccounts,
    customer: CustomerId,
    text: &str,
) -> Result<Vec<LineDraft>, InvoiceError> {
    if lines.is_empty() {
        return Err(InvoiceError::Empty);
    }
    let mut net: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut vat: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut gross = Decimal::ZERO;
    for l in lines {
        *net.entry(l.tax_code.clone()).or_default() += l.net.as_decimal();
        if !l.vat.is_zero() {
            *vat.entry(l.tax_code.clone()).or_default() += l.vat.as_decimal();
        }
        gross += l.net.as_decimal() + l.vat.as_decimal();
    }
    let amount = |d: Decimal| Money::from_decimal("amount", d).map_err(|_| InvoiceError::TooLarge);
    let mut out = Vec::new();
    for (code, n) in net {
        if n.is_zero() {
            continue;
        }
        out.push(LineDraft {
            account: accounts.sales_credits,
            partner: Partner::None,
            description: None,
            tax_code: Some(code),
            due_date: None,
            side: Side::Debit,
            amount: amount(n)?,
        });
    }
    for (code, v) in vat {
        let account_code = tax
            .code(&code)
            .and_then(|c| c.account_code.clone())
            .ok_or_else(|| InvoiceError::NoTaxAccount(code.clone()))?;
        let account = *accounts
            .chart
            .get(&account_code)
            .ok_or(InvoiceError::MissingAccount(account_code))?;
        out.push(LineDraft {
            account,
            partner: Partner::None,
            description: None,
            tax_code: Some(code),
            due_date: None,
            side: Side::Debit,
            amount: amount(v)?,
        });
    }
    out.push(LineDraft {
        account: accounts.receivables,
        partner: Partner::Customer(customer),
        description: Some(text.to_owned()),
        tax_code: None,
        due_date: None,
        side: Side::Credit,
        amount: amount(gross)?,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(rate: Option<i64>) -> InvoicedLine {
        InvoicedLine {
            quantity: 5,
            unit_price: Decimal::new(33333, 2),
            net: Money::parse("n", "1666.65").unwrap(),
            rate: rate.map(Decimal::from),
        }
    }

    #[test]
    fn units_are_valued_at_the_invoice_price_with_its_rate() {
        let f = figures(
            CreditReason::Damage,
            CreditAsk {
                quantity: Some(2),
                net: None,
            },
            line(Some(16)),
        )
        .unwrap();
        assert_eq!(f.net.to_string(), "666.66");
        // 106.6656 rounds to 106.67.
        assert_eq!(f.vat.to_string(), "106.67");
        assert_eq!(f.gross.to_string(), "773.33");
    }

    #[test]
    fn a_price_correction_credits_an_amount_and_exempt_lines_have_no_vat() {
        let f = figures(
            CreditReason::PriceCorrection,
            CreditAsk {
                quantity: None,
                net: Some(Money::parse("n", "100").unwrap()),
            },
            line(None),
        )
        .unwrap();
        assert_eq!((f.quantity, f.vat.to_string()), (0, "0.00".into()));
    }

    #[test]
    fn the_reason_decides_units_or_amount() {
        let units = CreditAsk {
            quantity: Some(1),
            net: None,
        };
        let amount = CreditAsk {
            quantity: None,
            net: Some(Money::parse("n", "1").unwrap()),
        };
        assert_eq!(
            figures(CreditReason::PriceCorrection, units, line(Some(16))),
            Err(CreditError::AmountExpected)
        );
        assert_eq!(
            figures(CreditReason::ShortDelivery, amount, line(Some(16))),
            Err(CreditError::UnitsExpected)
        );
        let zero = CreditAsk {
            quantity: Some(0),
            net: None,
        };
        assert_eq!(
            figures(CreditReason::Damage, zero, line(Some(16))),
            Err(CreditError::UnitsExpected)
        );
    }
}
