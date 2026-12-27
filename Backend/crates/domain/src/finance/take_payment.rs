//! Take payment (plan `finance-revision` section 6, F4): how one step's lines pay an order.
//!
//! The lines are used in a fixed order: the customer's balance, then each M-Pesa payment (its
//! whole amount arrived; what the order does not need stays on the customer's account), then
//! cash. Cash beyond what is left is change, given back or, if the customer asks, left on
//! their account. The step pays the whole order or nothing: a shortfall is refused, naming
//! what is still to pay.

use super::money::Money;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TakeError {
    #[error("the order has nothing left to pay")]
    NothingDue,
    #[error("the balance used is more than the order still to pay (KES {due})")]
    BalanceTooLarge { due: Money },
    #[error("the order is already covered without the cash: take no cash")]
    CashNotNeeded,
    #[error("KES {still} still to pay")]
    Short { still: Money },
    #[error("amounts too large")]
    Overflow,
}

/// What each line does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    /// Held for the order from the customer's existing balance.
    pub balance: Money,
    /// Held for the order from each M-Pesa payment, in order.
    pub mpesa_held: Vec<Money>,
    /// The cash recorded as a payment (handed over, less change given back).
    pub cash_recorded: Money,
    /// Held for the order from the cash.
    pub cash_held: Money,
    /// Given back to the customer.
    pub change_given: Money,
    /// Left on the customer's account: M-Pesa beyond the order and change kept.
    pub on_account: Money,
}

fn sub(a: Money, b: Money) -> Money {
    a.checked_sub(b).unwrap_or(Money::ZERO)
}

/// Splits the lines over `due`, what the order still has to pay (VAT included, less what is
/// already held for it).
pub fn split(
    due: Money,
    balance: Money,
    mpesa: &[Money],
    cash_tendered: Option<Money>,
    keep_change: bool,
) -> Result<Split, TakeError> {
    if due.is_zero() {
        return Err(TakeError::NothingDue);
    }
    if balance > due {
        return Err(TakeError::BalanceTooLarge { due });
    }
    let add = |a: Money, b: Money| a.checked_add(b).ok_or(TakeError::Overflow);
    let mut left = sub(due, balance);
    let mut on_account = Money::ZERO;
    let mut mpesa_held = Vec::with_capacity(mpesa.len());
    for m in mpesa {
        let take = (*m).min(left);
        left = sub(left, take);
        on_account = add(on_account, sub(*m, take))?;
        mpesa_held.push(take);
    }
    let (mut cash_recorded, mut cash_held, mut change_given) =
        (Money::ZERO, Money::ZERO, Money::ZERO);
    if let Some(c) = cash_tendered.filter(|c| !c.is_zero()) {
        if left.is_zero() {
            return Err(TakeError::CashNotNeeded);
        }
        cash_held = c.min(left);
        left = sub(left, cash_held);
        let change = sub(c, cash_held);
        if keep_change {
            cash_recorded = c;
            on_account = add(on_account, change)?;
        } else {
            cash_recorded = cash_held;
            change_given = change;
        }
    }
    if !left.is_zero() {
        return Err(TakeError::Short { still: left });
    }
    Ok(Split {
        balance,
        mpesa_held,
        cash_recorded,
        cash_held,
        change_given,
        on_account,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(s: &str) -> Money {
        Money::parse("amount", s).unwrap()
    }

    #[test]
    fn balance_then_mpesa_then_cash_with_change() {
        // 3,000 due: 1,000 balance, 1,500 M-Pesa, 1,000 cash handed over: 500 back.
        let s = split(m("3000"), m("1000"), &[m("1500")], Some(m("1000")), false).unwrap();
        assert_eq!(s.mpesa_held, vec![m("1500")]);
        assert_eq!((s.cash_recorded, s.cash_held), (m("500"), m("500")));
        assert_eq!((s.change_given, s.on_account), (m("500"), Money::ZERO));
        // The customer leaves the change on account instead.
        let s = split(m("3000"), m("1000"), &[m("1500")], Some(m("1000")), true).unwrap();
        assert_eq!((s.cash_recorded, s.cash_held), (m("1000"), m("500")));
        assert_eq!((s.change_given, s.on_account), (Money::ZERO, m("500")));
    }

    #[test]
    fn too_much_mpesa_stays_on_account_and_short_is_refused() {
        let s = split(m("1000"), Money::ZERO, &[m("1200")], None, false).unwrap();
        assert_eq!((s.mpesa_held[0], s.on_account), (m("1000"), m("200")));
        assert_eq!(
            split(m("1000"), Money::ZERO, &[m("1200")], Some(m("50")), false),
            Err(TakeError::CashNotNeeded)
        );
        assert_eq!(
            split(m("1000"), m("200"), &[m("300")], None, false),
            Err(TakeError::Short { still: m("500") })
        );
        assert_eq!(
            split(m("100"), m("200"), &[], None, false),
            Err(TakeError::BalanceTooLarge { due: m("100") })
        );
        assert_eq!(
            split(Money::ZERO, Money::ZERO, &[], Some(m("1")), false),
            Err(TakeError::NothingDue)
        );
    }
}
