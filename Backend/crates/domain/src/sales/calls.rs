//! Telesales calls and callbacks (plan `sales-orders`, phase 4; rule 10). Pure rules only.
//!
//! Calls are recorded by hand (PRD FR-06: no telephony integration): an agent starts a call
//! record when the phone rings or before dialling, takes an order in it if one comes, and ends
//! it with an outcome. A callback is a promise to call a customer back at a set time:
//! open → in progress → completed, or cancelled; completing one may schedule the next.

use crate::catalogue::catalogue_enum;

catalogue_enum!(
    /// Who rang whom.
    CallDirection, "direction" {
        Inbound => "inbound",
        Outbound => "outbound",
    }
);

catalogue_enum!(
    /// What a call or callback is for (finance phase 8.5): selling, or collecting what is
    /// owed. Collection calls are logged by `finance.collections` holders at the customer's
    /// home branch and never take an order.
    CallPurpose, "purpose" {
        Sales => "sales",
        Collections => "collections",
    }
);

catalogue_enum!(
    /// A call record is open while the agent is on the phone.
    CallStatus, "status" {
        InProgress => "in_progress",
        Ended => "ended",
    }
);

catalogue_enum!(
    /// How a call ended.
    CallOutcome, "outcome" {
        OrderTaken => "order_taken",
        CallbackScheduled => "callback_scheduled",
        Information => "information",
        NoAnswer => "no_answer",
        NotInterested => "not_interested",
        Complaint => "complaint",
        Other => "other",
    }
);

catalogue_enum!(
    /// Where a callback is.
    CallbackStatus, "status" {
        Open => "open",
        InProgress => "in_progress",
        Completed => "completed",
        Cancelled => "cancelled",
    }
);

/// The longest call a record may claim: 4 hours.
pub const MAX_CALL_SECONDS: i32 = 4 * 60 * 60;
/// A call may be recorded up to 7 days after it started.
pub const MAX_BACKDATE_DAYS: i64 = 7;
/// A callback may be due up to a year ahead.
pub const MAX_CALLBACK_DAYS: i64 = 366;
/// Callbacks due within this many minutes either side of now are "due now".
pub const DUE_NOW_MINUTES: i64 = 15;

pub fn call_code(number: i32) -> String {
    format!("CALL-{number:05}")
}

impl CallbackStatus {
    /// Open and in-progress callbacks can still be rescheduled, started, completed or cancelled.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Open | Self::InProgress)
    }
}

/// A trimmed text of `min..=max` characters, or why not.
pub fn text(raw: &str, min: usize, max: usize) -> Result<String, String> {
    let t = raw.trim();
    let n = t.chars().count();
    if n < min {
        return Err(if min == 1 {
            "is required".into()
        } else {
            format!("needs at least {min} characters")
        });
    }
    if n > max {
        return Err(format!("must be at most {max} characters"));
    }
    Ok(t.to_owned())
}

/// An optional text: blank is none.
pub fn optional_text(raw: Option<&str>, max: usize) -> Result<Option<String>, String> {
    match raw.map(str::trim).filter(|t| !t.is_empty()) {
        None => Ok(None),
        Some(t) => text(t, 1, max).map(Some),
    }
}

/// A call's duration in seconds.
pub fn duration(seconds: i32) -> Result<i32, String> {
    if (0..=MAX_CALL_SECONDS).contains(&seconds) {
        Ok(seconds)
    } else {
        Err(format!("must be between 0 and {MAX_CALL_SECONDS} seconds"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_texts() {
        assert_eq!(call_code(1), "CALL-00001");
        assert_eq!(call_code(123456), "CALL-123456");
        assert_eq!(text("  hi ", 1, 5).unwrap(), "hi");
        assert!(text("   ", 1, 5).is_err());
        assert!(text("abcdef", 1, 5).is_err());
        assert_eq!(optional_text(Some("  "), 5).unwrap(), None);
        assert!(duration(-1).is_err());
        assert!(duration(MAX_CALL_SECONDS + 1).is_err());
        assert_eq!(duration(90).unwrap(), 90);
    }

    #[test]
    fn open_callbacks() {
        assert!(CallbackStatus::Open.is_open());
        assert!(CallbackStatus::InProgress.is_open());
        assert!(!CallbackStatus::Completed.is_open());
        assert!(!CallbackStatus::Cancelled.is_open());
        assert_eq!(CallOutcome::OrderTaken.as_str(), "order_taken");
    }
}
