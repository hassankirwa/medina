//! Refunds to customers (plan `finance-revision` section 8, F6; ADR 0024).

use std::fmt;

use super::money::Money;

/// How a refund reaches the customer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefundMethod {
    Mpesa,
    Bank,
    Cash,
}

impl RefundMethod {
    /// Also the kind of the journal the money usually leaves from.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mpesa => "mpesa",
            Self::Bank => "bank",
            Self::Cash => "cash",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "mpesa" => Some(Self::Mpesa),
            "bank" => Some(Self::Bank),
            "cash" => Some(Self::Cash),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mpesa => "M-Pesa",
            Self::Bank => "Bank transfer",
            Self::Cash => "Cash",
        }
    }

    /// The way the customer paid: a cheque goes back by bank. `None` for a credit that is not
    /// a payment.
    pub fn preferred(payment_method: Option<&str>) -> Option<Self> {
        match payment_method? {
            "mpesa" => Some(Self::Mpesa),
            "bank_transfer" | "cheque" => Some(Self::Bank),
            "cash" => Some(Self::Cash),
            _ => None,
        }
    }

    /// The journals it may leave from: cash from the branch's cash till; M-Pesa and bank
    /// refunds from either of the branch's till and bank account.
    pub fn leaves_from(self, journal_kind: &str) -> bool {
        match self {
            Self::Cash => journal_kind == "cash",
            Self::Mpesa | Self::Bank => matches!(journal_kind, "mpesa" | "bank"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefundStatus {
    /// Asked for: finance prepares it (or the head of branch approves a small cash one).
    Requested,
    /// The director decides.
    Prepared,
    /// Decided, not yet sent.
    Approved,
    /// Sent, posted and matched to the payment.
    Paid,
    Rejected,
    /// Taken back by who asked.
    Withdrawn,
    /// Sent, but it failed or came back: the money is the customer's balance again.
    Returned,
}

impl RefundStatus {
    pub const ALL: [Self; 7] = [
        Self::Requested,
        Self::Prepared,
        Self::Approved,
        Self::Paid,
        Self::Rejected,
        Self::Withdrawn,
        Self::Returned,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Prepared => "prepared",
            Self::Approved => "approved",
            Self::Paid => "paid",
            Self::Rejected => "rejected",
            Self::Withdrawn => "withdrawn",
            Self::Returned => "returned",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == raw)
    }

    /// Asked for and not yet sent or stopped: its money is set aside.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Requested | Self::Prepared | Self::Approved)
    }
}

impl fmt::Display for RefundStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What may still be refunded of a credit: what is open on it and not held, and never more
/// than the money really received (`received`: a payment's amount less its earlier refunds;
/// VAT the customer withheld was never received). Unconfirmed money: nothing.
pub fn refundable(confirmed: bool, open: Money, held: Money, received: Option<Money>) -> Money {
    if !confirmed {
        return Money::ZERO;
    }
    let free = open.checked_sub(held).unwrap_or(Money::ZERO);
    received.map_or(free, |r| free.min(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(raw: &str) -> Money {
        Money::parse("amount", raw).expect("money")
    }

    #[test]
    fn only_confirmed_unheld_received_money_is_refundable() {
        assert_eq!(refundable(true, m("5000"), m("0"), None), m("5000"));
        assert_eq!(refundable(true, m("5000"), m("3000"), None), m("2000"));
        assert_eq!(refundable(true, m("5000"), m("5000"), None), Money::ZERO);
        assert_eq!(refundable(false, m("5000"), m("0"), None), Money::ZERO);
        // 1,000 on account, 50 of it a withholding certificate.
        assert_eq!(
            refundable(true, m("1000"), m("0"), Some(m("950"))),
            m("950")
        );
        assert_eq!(refundable(true, m("300"), m("0"), Some(m("950"))), m("300"));
    }

    #[test]
    fn a_refund_goes_back_the_way_the_customer_paid() {
        for (paid, back) in [
            ("mpesa", RefundMethod::Mpesa),
            ("bank_transfer", RefundMethod::Bank),
            ("cheque", RefundMethod::Bank),
            ("cash", RefundMethod::Cash),
        ] {
            assert_eq!(RefundMethod::preferred(Some(paid)), Some(back));
        }
        assert_eq!(RefundMethod::preferred(None), None);
        assert!(RefundMethod::Mpesa.leaves_from("bank"));
        assert!(!RefundMethod::Cash.leaves_from("bank"));
        assert!(!RefundMethod::Bank.leaves_from("cash"));
    }

    #[test]
    fn statuses_read_back() {
        for s in RefundStatus::ALL {
            assert_eq!(RefundStatus::parse(s.as_str()), Some(s));
        }
        assert!(RefundStatus::Approved.is_open() && !RefundStatus::Paid.is_open());
    }
}
