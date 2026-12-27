//! My Tasks (plan `sales-customers`, phase 4; design X1): everything waiting for the signed-in
//! person's decision, across modules, and what they decided in the last 90 days.
//!
//! - A document is listed when the caller holds the permission its own approve step checks,
//!   where that step checks it: `pricing.approve` (price changes and agreements),
//!   `customers.credit.approve` (credit limits), `procurement.po.approve` (purchase orders),
//!   `catalogue.approve` (catalogue records), all organization-wide; `transfers.approve` at
//!   the supplying site; `inventory.quality.release` at the receipt's site; a sales order
//!   exception by its kind at the selling site (`pricing.override` for a price,
//!   `sales.order.approve_exception` or `customers.credit.approve` for credit,
//!   `sales.order.approve_exception` for a licence).
//! - The caller's own documents are listed too, marked `self_created`: they hold the
//!   permission but the approve step refuses them (`SELF_APPROVAL`), so the screen shows the
//!   approve button disabled instead of hiding the work.
//! - Credit control (plan `finance` 8.6): a credit hold for finance (`finance.manage`) and
//!   the head of the customer's home branch (`sales.order.approve_exception` there); a broken
//!   promise for the customer's collections assignee and finance; a write-off for the
//!   director (`finance.approve`). Narrowed in the query before the bound.
//! - A refund (plan `finance-revision` 8) for whoever takes its next step: finance prepares and
//!   sends it, the director (or the head of branch, small cash) approves, the counter hands
//!   over cash.
//! - Waiting: oldest first. Done: newest decision first.

use medina_domain::identity::{BranchScope, Permission};
use medina_domain::shared::ids::{BranchId, PriceChangeId};
use time::{Duration, OffsetDateTime};

use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::costing::CostStore;
use crate::ports::pricing::PriceStore;
use crate::ports::settings::SettingsStore;
use crate::ports::store::OrganizationStore;
use crate::ports::tasks::{
    CreditTaskReach, OrderExceptionReach, StakePart, TaskDecision, TaskRow, TaskStore, TaskType,
};
use crate::ports::transfers::TransferStore;
use crate::pricing;
use crate::sales_orders;
use medina_domain::sales::orders::ExceptionKind;

/// How far back "Done by me" reaches.
pub const DONE_DAYS: i64 = 90;
/// Price changes with more lines than this are not checked for prices under the minimum in
/// the inbox (an imported list can have thousands); their page shows it.
const BELOW_MINIMUM_LINES: i64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskView {
    #[default]
    Waiting,
    Done,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskFilter {
    pub view: TaskView,
    pub task_type: Option<TaskType>,
    pub branch: Option<BranchId>,
    /// `next_cursor` of the previous page.
    pub after: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub row: TaskRow,
    /// The caller drafted, edited or submitted it: listed, but someone else decides it.
    pub self_created: bool,
}

impl Task {
    /// Unique within the inbox, and the paging cursor: `type:document[:line]`, and for a
    /// quality decision its outcome (one line may be partly released and partly held).
    pub fn key(&self) -> String {
        let mut key = format!("{}:{}", self.row.task_type.as_str(), self.row.document_id);
        if let Some(line) = self.row.line_no {
            key.push_str(&format!(":{line}"));
        }
        if self.row.task_type == TaskType::QualityRelease {
            match self.row.decision {
                Some(TaskDecision::Released) => key.push_str(":released"),
                Some(TaskDecision::Held) => key.push_str(":held"),
                _ => {}
            }
        }
        // One line can wait on two reviews (from quarantine and from on hold).
        if self.row.task_type == TaskType::QualityReview
            && let Some(review) = &self.row.collection
        {
            key.push_str(&format!(":{review}"));
        }
        key
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPage {
    pub items: Vec<Task>,
    pub next_cursor: Option<String>,
    /// Every task matching the filter (all pages): the count on the My Tasks tile.
    pub total: usize,
}

/// The permission a task type's decision needs.
fn permission(t: TaskType) -> Permission {
    match t {
        TaskType::PriceChange | TaskType::PriceAgreement => Permission::PricingApprove,
        TaskType::CreditLimit => Permission::CustomersCreditApprove,
        TaskType::Transfer => Permission::TransferApprove,
        TaskType::PurchaseOrder => Permission::PurchaseOrderApprove,
        TaskType::Catalogue => Permission::CatalogueApprove,
        TaskType::QualityRelease => Permission::QualityRelease,
        // The kind decides (see `may_decide`); this is the one listed for the type.
        TaskType::SalesOrder => Permission::OrderApproveException,
        // Sales supervisors and heads of branch hold pricing.override at their sites.
        TaskType::ShortPick => Permission::PriceOverride,
        TaskType::DeliveryRun => Permission::OrderApproveException,
        TaskType::SupplierBill
        | TaskType::PaymentRun
        | TaskType::ManualAdjustment
        | TaskType::CreditNote => Permission::FinanceApprove,
        // A notice for whoever issues invoices.
        TaskType::DeliveriesToInvoice => Permission::FinanceManage,
        // Finance; or the head of the home branch (see `may_decide`).
        TaskType::CreditHold => Permission::FinanceManage,
        // The assignee holds it; finance sees every one (narrowed in the query).
        TaskType::BrokenPromise => Permission::FinanceCollections,
        TaskType::WriteOff | TaskType::VatRelief => Permission::FinanceApprove,
        TaskType::StockCount => Permission::CountApprove,
        TaskType::PaymentPhone => Permission::FinancePaymentCheckerApprove,
        // The head of the seller's branch clears the stop.
        TaskType::StoppedSeller => Permission::FinancePaymentAccountsManage,
        // Overdue ones also need customers.balance.override (see `may_decide`).
        TaskType::BalanceHold => Permission::CustomersBalanceApprove,
        TaskType::QualityReview => Permission::QualityConfirm,
        // The step decides (see `may_decide`).
        TaskType::Refund => Permission::FinanceApprove,
    }
}

/// The sales order exception kind of a task.
fn exception_kind(row: &TaskRow) -> Option<ExceptionKind> {
    row.collection.as_deref().and_then(|c| c.parse().ok())
}

/// The sales order exceptions the caller may decide (see `sales_orders::may_decide_kind`), for
/// narrowing the waiting queue before its bound; `may_decide` still checks each row's site.
fn order_reach(p: &Principal) -> OrderExceptionReach {
    let mut at_sites = Vec::new();
    if p.access.has(Permission::PriceOverride) {
        at_sites.push(ExceptionKind::Price.as_str().to_owned());
    }
    if p.access.has(Permission::OrderApproveException) {
        at_sites.push(ExceptionKind::Credit.as_str().to_owned());
        at_sites.push(ExceptionKind::Licence.as_str().to_owned());
    }
    OrderExceptionReach {
        at_sites,
        credit_everywhere: p.access.has(Permission::CustomersCreditApprove),
    }
}

/// The credit control tasks the caller sees, for narrowing in the query.
fn credit_reach(p: &Principal) -> CreditTaskReach {
    let finance = p.access.has(Permission::FinanceManage);
    let hold_sites = match p.access.branch_scope() {
        BranchScope::All => Vec::new(),
        BranchScope::Only(set) => set
            .iter()
            .copied()
            .filter(|b| {
                p.access
                    .require_at(Permission::OrderApproveException, *b)
                    .is_ok()
            })
            .collect(),
    };
    let heads_everywhere = matches!(p.access.branch_scope(), BranchScope::All)
        && p.access
            .require_somewhere(Permission::OrderApproveException)
            .is_ok();
    CreditTaskReach {
        holds_everywhere: finance || heads_everywhere,
        hold_sites,
        promises_everywhere: finance,
        assignee: Some(p.user_id),
    }
}

/// Whether the caller may decide this task where it is decided.
fn may_decide(p: &Principal, row: &TaskRow) -> bool {
    let needed = permission(row.task_type);
    match row.task_type {
        TaskType::CreditHold => {
            p.access.has(Permission::FinanceManage)
                || row.branch_id.is_some_and(|b| {
                    p.access
                        .require_at(Permission::OrderApproveException, b)
                        .is_ok()
                })
        }
        TaskType::SalesOrder => match (row.branch_id, exception_kind(row)) {
            (Some(site), Some(kind)) => sales_orders::may_decide_kind(p, kind, site),
            _ => false,
        },
        TaskType::Transfer
        | TaskType::QualityRelease
        | TaskType::ShortPick
        | TaskType::DeliveryRun
        | TaskType::StockCount
        | TaskType::StoppedSeller
        | TaskType::QualityReview => row
            .branch_id
            .is_some_and(|b| p.access.require_at(needed, b).is_ok()),
        TaskType::BalanceHold => row.branch_id.is_some_and(|b| {
            let kinds = row.collection.as_deref().unwrap_or_default();
            let overdue_ok = !kinds.contains("overdue")
                || (p
                    .access
                    .require_at(Permission::CustomersBalanceOverride, b)
                    .is_ok()
                    && row.requested_by != Some(p.user_id));
            let branch_ok = !kinds.contains("cross_branch")
                || p.access
                    .require_at(Permission::CustomersBalanceApprove, b)
                    .is_ok();
            overdue_ok && branch_ok
        }),
        TaskType::Refund => {
            let at = |needed| {
                row.branch_id
                    .is_some_and(|b| p.access.require_at(needed, b).is_ok())
            };
            match row.collection.as_deref() {
                Some("prepare" | "send") => p.access.has(Permission::FinanceManage),
                Some("small_cash") => {
                    p.access.has(Permission::FinanceManage)
                        || at(Permission::FinanceRefundApproveCash)
                }
                Some("hand_over") => at(Permission::FinanceCounter),
                _ => p.access.has(needed),
            }
        }
        _ => p.access.has(needed),
    }
}

/// Whether the caller made the document, so someone else decides it. Finance may prepare or
/// send a refund it asked for: only approving is for someone else.
fn self_created(p: &Principal, row: &TaskRow) -> bool {
    row.makers.contains(&p.user_id)
        && !(row.task_type == TaskType::Refund
            && row.collection.as_deref() == Some("small_cash")
            && p.access.has(Permission::FinanceManage))
}

/// The task types the caller holds the deciding permission for (anywhere).
pub fn decidable_types(p: &Principal) -> Vec<TaskType> {
    TaskType::ALL
        .into_iter()
        .filter(|t| match t {
            TaskType::SalesOrder => {
                p.access.has(Permission::CustomersCreditApprove)
                    || p.access
                        .require_somewhere(Permission::OrderApproveException)
                        .is_ok()
                    || p.access
                        .require_somewhere(Permission::PriceOverride)
                        .is_ok()
            }
            TaskType::CreditHold => {
                p.access.has(Permission::FinanceManage)
                    || p.access
                        .require_somewhere(Permission::OrderApproveException)
                        .is_ok()
            }
            TaskType::BalanceHold => {
                p.access
                    .require_somewhere(Permission::CustomersBalanceApprove)
                    .is_ok()
                    || p.access
                        .require_somewhere(Permission::CustomersBalanceOverride)
                        .is_ok()
            }
            TaskType::Refund => [
                Permission::FinanceManage,
                Permission::FinanceApprove,
                Permission::FinanceRefundApproveCash,
                Permission::FinanceCounter,
            ]
            .into_iter()
            .any(|needed| p.access.require_somewhere(needed).is_ok()),
            _ => p.access.require_somewhere(permission(*t)).is_ok(),
        })
        .collect()
}

/// Adds the count of lines under the minimum to small price change requests.
async fn add_below_minimum<S>(store: &S, p: &Principal, task: &mut Task)
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    let lines = task.row.stake.iter().find_map(|s| match s {
        StakePart::Lines { count } => Some(*count),
        _ => None,
    });
    if lines.is_none_or(|n| n > BELOW_MINIMUM_LINES) {
        return;
    }
    let id = PriceChangeId::from_uuid(task.row.document_id);
    // The inbox still lists the request when its figures cannot be read (no pricing
    // setting yet, a SKU without cost …); its page explains.
    let Ok(view) = pricing::get_change(store, p, id).await else {
        return;
    };
    let below = view.lines.iter().filter(|l| l.new.needs_override()).count();
    if below > 0 {
        task.row.stake.push(StakePart::BelowMinimum {
            count: below as i64,
        });
    }
}

pub async fn my_tasks<S>(store: &S, p: &Principal, filter: &TaskFilter) -> AppResult<TaskPage>
where
    S: TaskStore + PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    let limit = filter.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(AppError::field("limit", "must be between 1 and 200"));
    }
    let org = p.organization_id();
    let mut tasks: Vec<Task> = match filter.view {
        TaskView::Waiting => {
            let mut types = decidable_types(p);
            if let Some(t) = filter.task_type {
                types.retain(|x| *x == t);
            }
            if types.is_empty() {
                Vec::new()
            } else {
                // A membership's branch-scoped permissions hold at every branch of its scope.
                let sites: Option<Vec<BranchId>> = match p.access.branch_scope() {
                    BranchScope::All => None,
                    BranchScope::Only(set) => Some(set.iter().copied().collect()),
                };
                store
                    .waiting_tasks(
                        org,
                        &types,
                        sites.as_deref(),
                        &order_reach(p),
                        &credit_reach(p),
                    )
                    .await?
                    .into_iter()
                    .filter(|r| may_decide(p, r))
                    .map(|row| Task {
                        self_created: self_created(p, &row),
                        row,
                    })
                    .collect()
            }
        }
        TaskView::Done => {
            let types: Vec<TaskType> = match filter.task_type {
                Some(t) => vec![t],
                None => TaskType::ALL.to_vec(),
            };
            let since = OffsetDateTime::now_utc() - Duration::days(DONE_DAYS);
            store
                .decided_tasks(org, p.user_id, &types, since)
                .await?
                .into_iter()
                .map(|row| Task {
                    self_created: false,
                    row,
                })
                .collect()
        }
    };
    // Only narrows what the caller may already decide: an organization-wide approver holding
    // no branch grant (a director) may still filter by the branch a document belongs to.
    if let Some(b) = filter.branch {
        tasks.retain(|t| t.row.branch_id == Some(b));
    }
    match filter.view {
        TaskView::Waiting => {
            tasks.sort_by_key(|t| (t.row.requested_at, t.key()));
        }
        TaskView::Done => {
            tasks.sort_by_key(|t| std::cmp::Reverse((t.row.decided_at, t.key())));
        }
    }
    let total = tasks.len();
    let start = match &filter.after {
        Some(after) => tasks
            .iter()
            .position(|t| &t.key() == after)
            .map(|i| i + 1)
            .ok_or_else(|| AppError::field("after", "is not a task of this list"))?,
        None => 0,
    };
    let mut items: Vec<Task> = tasks
        .into_iter()
        .skip(start)
        .take(limit as usize + 1)
        .collect();
    let next_cursor = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(Task::key)
    } else {
        None
    };
    if filter.view == TaskView::Waiting {
        for task in &mut items {
            if matches!(
                task.row.task_type,
                TaskType::PriceChange | TaskType::PriceAgreement
            ) {
                add_below_minimum(store, p, task).await;
            }
        }
    }
    Ok(TaskPage {
        items,
        next_cursor,
        total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use medina_domain::shared::ids::UserId;
    use uuid::Uuid;

    fn row(t: TaskType, at: i64) -> TaskRow {
        TaskRow {
            task_type: t,
            document_id: Uuid::now_v7(),
            line_no: None,
            number: Some(1),
            title: "x".into(),
            collection: None,
            agreement_id: None,
            agreement_new: false,
            requested_by: Some(UserId::new()),
            requested_by_name: Some("A".into()),
            requested_at: OffsetDateTime::from_unix_timestamp(at).unwrap(),
            branch_id: None,
            branch_name: None,
            makers: Vec::new(),
            stake: Vec::new(),
            decision: None,
            decided_at: None,
        }
    }

    #[test]
    fn keys_tell_lines_of_one_receipt_apart() {
        let mut a = Task {
            row: row(TaskType::QualityRelease, 1),
            self_created: false,
        };
        a.row.line_no = Some(1);
        let mut b = a.clone();
        b.row.line_no = Some(2);
        assert_ne!(a.key(), b.key());
        assert!(a.key().starts_with("quality_release:"));
        // A line partly released and partly held is two decisions.
        let mut held = a.clone();
        held.row.decision = Some(TaskDecision::Held);
        let mut released = a.clone();
        released.row.decision = Some(TaskDecision::Released);
        assert_ne!(held.key(), released.key());
    }

    #[test]
    fn every_type_has_a_deciding_permission() {
        for t in TaskType::ALL {
            let p = permission(t);
            assert!(
                p.code().ends_with("approve")
                    || p.code().ends_with("release")
                    || p.code().ends_with("approve_exception")
                    // QA's second sign-off.
                    || (t == TaskType::QualityReview && p.code() == "inventory.quality.confirm")
                    // A notice (short picks): whoever may override a price at the site.
                    || (t == TaskType::ShortPick && p.code() == "pricing.override")
                    // A notice (deliveries to invoice): whoever issues invoices.
                    || (t == TaskType::DeliveriesToInvoice && p.code() == "finance.manage")
                    // Credit holds: finance releases them (or the head of branch).
                    || (t == TaskType::CreditHold && p.code() == "finance.manage")
                    // A stopped seller: the head of branch clears the stop.
                    || (t == TaskType::StoppedSeller
                        && p.code() == "finance.payment_accounts.manage")
                    // A notice (broken promises): collections staff.
                    || (t == TaskType::BrokenPromise && p.code() == "finance.collections")
            );
        }
    }
}
