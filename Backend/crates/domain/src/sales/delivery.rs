//! Packing, delivery runs and proof of delivery (plan `sales-delivery`, phase 2). Pure rules.
//!
//! Stock leaves the ledger at delivery (G1). Picked units are staged, then packed (checked by a
//! second person, G4), then in transit on a dispatched run, then delivered. What comes back
//! from the road goes back to staging, packed and ready again (G8), unless it was refused or
//! damaged: then it goes to quarantine or damaged and leaves the order.

use crate::catalogue::catalogue_enum;

catalogue_enum!(
    /// `packed`: counted and checked; `sent_back`: the counts did not match, back to the picker.
    PackOutcome, "outcome" {
        Packed => "packed",
        SentBack => "sent_back",
    }
);

catalogue_enum!(
    /// A run is planned (stops can change), dispatched (on the road), completed (every
    /// stop's outcome recorded) or cancelled (while planned; its stops released).
    RunStatus, "status" {
        Planned => "planned",
        Dispatched => "dispatched",
        Completed => "completed",
        Cancelled => "cancelled",
    }
);

catalogue_enum!(
    /// A packed sales order, or a transfer already dispatched by its own command (G6).
    StopKind, "kind" {
        Order => "order",
        Transfer => "transfer",
    }
);

catalogue_enum!(
    /// A stop's outcome, recorded by the warehouse when the driver is back (G7, BD-49).
    StopStatus, "status" {
        Pending => "pending",
        Delivered => "delivered",
        PartlyDelivered => "partly_delivered",
        Failed => "failed",
    }
);

catalogue_enum!(
    /// Why nothing was delivered. `refused`: the goods go to quarantine for a quality decision;
    /// otherwise back to staging, ready to send again (G8).
    FailureReason, "failure_reason" {
        Closed => "closed",
        Refused => "refused",
        WrongAddress => "wrong_address",
        Other => "other",
    }
);

/// Most stops on one run.
pub const MAX_STOPS: usize = 200;
/// Largest scan of a signed note or photo (G12).
pub const MAX_SCAN_BYTES: usize = 5 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryError {
    pub field: String,
    pub message: String,
}

fn invalid(field: impl Into<String>, message: impl Into<String>) -> DeliveryError {
    DeliveryError {
        field: field.into(),
        message: message.into(),
    }
}

/// What one order line on the road came to, in sale units. What is not delivered, refused or
/// damaged comes back to staging.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineOutcome {
    pub line_no: i32,
    pub delivered: i64,
    pub returned: i64,
    pub refused: i64,
    pub damaged: i64,
}

/// What the warehouse says about one line of a partly delivered stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineReport {
    pub line_no: i32,
    pub delivered: i64,
    pub refused: i64,
    pub damaged: i64,
}

/// Each line's outcome for a stop, from the units each line has in transit (`on_road`, by line
/// number). Delivered: all of it. Failed: none of it, refused to quarantine or else back to
/// staging. Partly delivered: as reported, the rest back to staging; at least one unit
/// delivered and at least one not.
pub fn stop_outcome(
    status: StopStatus,
    failure: Option<FailureReason>,
    on_road: &[(i32, i64)],
    reports: &[LineReport],
) -> Result<Vec<LineOutcome>, DeliveryError> {
    match status {
        StopStatus::Pending => Err(invalid(
            "outcome",
            "record delivered, partly delivered or failed",
        )),
        StopStatus::Delivered => {
            if !reports.is_empty() {
                return Err(invalid(
                    "lines",
                    "only a partly delivered stop lists its lines",
                ));
            }
            Ok(on_road
                .iter()
                .map(|&(line_no, n)| LineOutcome {
                    line_no,
                    delivered: n,
                    ..LineOutcome::default()
                })
                .collect())
        }
        StopStatus::Failed => {
            if !reports.is_empty() {
                return Err(invalid(
                    "lines",
                    "only a partly delivered stop lists its lines",
                ));
            }
            let refused = failure == Some(FailureReason::Refused);
            Ok(on_road
                .iter()
                .map(|&(line_no, n)| LineOutcome {
                    line_no,
                    returned: if refused { 0 } else { n },
                    refused: if refused { n } else { 0 },
                    ..LineOutcome::default()
                })
                .collect())
        }
        StopStatus::PartlyDelivered => {
            let mut out: Vec<LineOutcome> = on_road
                .iter()
                .map(|&(line_no, n)| LineOutcome {
                    line_no,
                    returned: n,
                    ..LineOutcome::default()
                })
                .collect();
            let mut seen = Vec::new();
            for (i, r) in reports.iter().enumerate() {
                if seen.contains(&r.line_no) {
                    return Err(invalid(format!("lines[{i}]"), "each line once"));
                }
                seen.push(r.line_no);
                let Some(o) = out.iter_mut().find(|o| o.line_no == r.line_no) else {
                    return Err(invalid(
                        format!("lines[{i}].line_no"),
                        "has nothing on this run",
                    ));
                };
                if r.delivered < 0 || r.refused < 0 || r.damaged < 0 {
                    return Err(invalid(format!("lines[{i}]"), "whole units, zero or more"));
                }
                let used = r
                    .delivered
                    .checked_add(r.refused)
                    .and_then(|x| x.checked_add(r.damaged))
                    .filter(|&x| x <= o.returned)
                    .ok_or_else(|| {
                        invalid(
                            format!("lines[{i}]"),
                            format!("at most the {} units on the run", o.returned),
                        )
                    })?;
                o.delivered = r.delivered;
                o.refused = r.refused;
                o.damaged = r.damaged;
                o.returned -= used;
            }
            let delivered: i64 = out.iter().map(|o| o.delivered).sum();
            let total: i64 = on_road.iter().map(|&(_, n)| n).sum();
            if delivered == 0 {
                return Err(invalid(
                    "lines",
                    "nothing delivered: record the stop as failed",
                ));
            }
            if delivered == total {
                return Err(invalid(
                    "lines",
                    "everything delivered: record the stop as delivered",
                ));
            }
            Ok(out)
        }
    }
}

/// Splits `units` base units over batches held in `rows` (key, base units), in the given order
/// (earliest expiry first), taking at most what each holds. Returns what each row gives.
pub fn take_in_order<K: Clone>(rows: &[(K, i64)], units: i64) -> Vec<(K, i64)> {
    let mut left = units.max(0);
    let mut out = Vec::new();
    for (key, have) in rows {
        if left == 0 {
            break;
        }
        let n = left.min((*have).max(0));
        if n > 0 {
            out.push((key.clone(), n));
            left -= n;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(line_no: i32, delivered: i64, refused: i64, damaged: i64) -> LineReport {
        LineReport {
            line_no,
            delivered,
            refused,
            damaged,
        }
    }

    #[test]
    fn delivered_takes_everything_on_the_road() {
        let out = stop_outcome(StopStatus::Delivered, None, &[(1, 4), (2, 2)], &[]).unwrap();
        assert_eq!(out.iter().map(|o| o.delivered).sum::<i64>(), 6);
        assert!(out.iter().all(|o| o.returned == 0));
    }

    #[test]
    fn failed_returns_or_quarantines() {
        let back = stop_outcome(
            StopStatus::Failed,
            Some(FailureReason::Closed),
            &[(1, 4)],
            &[],
        )
        .unwrap();
        assert_eq!(back[0].returned, 4);
        let refused = stop_outcome(
            StopStatus::Failed,
            Some(FailureReason::Refused),
            &[(1, 4)],
            &[],
        )
        .unwrap();
        assert_eq!((refused[0].returned, refused[0].refused), (0, 4));
    }

    #[test]
    fn partly_delivered_splits_and_returns_the_rest() {
        let out = stop_outcome(
            StopStatus::PartlyDelivered,
            None,
            &[(1, 4), (2, 2)],
            &[report(1, 3, 1, 0)],
        )
        .unwrap();
        assert_eq!(
            out,
            vec![
                LineOutcome {
                    line_no: 1,
                    delivered: 3,
                    returned: 0,
                    refused: 1,
                    damaged: 0
                },
                LineOutcome {
                    line_no: 2,
                    delivered: 0,
                    returned: 2,
                    refused: 0,
                    damaged: 0
                },
            ]
        );
    }

    #[test]
    fn partly_delivered_is_refused_when_it_is_all_or_nothing_or_too_much() {
        let on = [(1, 4)];
        assert!(
            stop_outcome(
                StopStatus::PartlyDelivered,
                None,
                &on,
                &[report(1, 0, 0, 0)]
            )
            .is_err()
        );
        assert!(
            stop_outcome(
                StopStatus::PartlyDelivered,
                None,
                &on,
                &[report(1, 4, 0, 0)]
            )
            .is_err()
        );
        assert!(
            stop_outcome(
                StopStatus::PartlyDelivered,
                None,
                &on,
                &[report(1, 3, 2, 0)]
            )
            .is_err()
        );
        assert!(
            stop_outcome(
                StopStatus::PartlyDelivered,
                None,
                &on,
                &[report(9, 1, 0, 0)]
            )
            .is_err()
        );
    }

    #[test]
    fn every_unit_is_accounted_for() {
        // Property: for any report within bounds, delivered + returned + refused + damaged
        // equals what was on the road, line by line.
        for d in 0..=5 {
            for r in 0..=5 {
                for g in 0..=5 {
                    if let Ok(out) = stop_outcome(
                        StopStatus::PartlyDelivered,
                        None,
                        &[(1, 5), (2, 3)],
                        &[report(1, d, r, g)],
                    ) {
                        assert_eq!(
                            out[0].delivered + out[0].returned + out[0].refused + out[0].damaged,
                            5
                        );
                        assert_eq!(out[1].returned, 3);
                    }
                }
            }
        }
    }

    #[test]
    fn take_in_order_takes_earliest_first() {
        let rows = [("a", 3), ("b", 5), ("c", 2)];
        assert_eq!(take_in_order(&rows, 6), vec![("a", 3), ("b", 3)]);
        assert_eq!(take_in_order(&rows, 0), vec![]);
        assert_eq!(take_in_order(&rows, 99), vec![("a", 3), ("b", 5), ("c", 2)]);
    }
}
