//! Authorization rules: permissions, their scope, and the access a membership grants.
//!
//! Authentication (who the caller is) is delegated to the identity provider. This module
//! only answers "may this member do X, and where?". Permission (what) and branch scope
//! (where) are granted separately (PRD §4). There is no administrator bypass: a role only
//! has the permissions listed for it.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::shared::ids::BranchId;

/// Whether a permission needs a branch grant to be usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionScope {
    /// Applies across the organization (user management, catalogue approval…).
    Organization,
    /// Usable only at branches the member is granted.
    Branch,
}

macro_rules! permissions {
    ($( $variant:ident => ($code:literal, $scope:ident) ),+ $(,)?) => {
        /// Every permission the system checks. The `permissions` table seeded by migrations
        /// must contain exactly these codes (enforced by a database test).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Permission { $($variant),+ }

        impl Permission {
            pub const ALL: &'static [Permission] = &[$(Permission::$variant),+];

            pub const fn code(self) -> &'static str {
                match self { $(Permission::$variant => $code),+ }
            }

            pub const fn scope(self) -> PermissionScope {
                match self { $(Permission::$variant => PermissionScope::$scope),+ }
            }
        }

        impl FromStr for Permission {
            type Err = UnknownPermission;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($code => Ok(Permission::$variant),)+
                    other => Err(UnknownPermission(other.to_owned())),
                }
            }
        }
    };
}

permissions! {
    BranchManage => ("organization.branch.manage", Organization),
    UserRead => ("identity.user.read", Organization),
    UserManage => ("identity.user.manage", Organization),
    SessionRevoke => ("identity.session.revoke", Organization),
    AuditRead => ("audit.read", Organization),
    ComplianceRead => ("compliance.read", Organization),
    ComplianceManage => ("compliance.manage", Organization),
    CatalogueRead => ("catalogue.read", Organization),
    CatalogueDraft => ("catalogue.draft", Organization),
    CatalogueApprove => ("catalogue.approve", Organization),
    PricingManage => ("pricing.manage", Organization),
    PricingApprove => ("pricing.approve", Organization),
    SupplierManage => ("procurement.supplier.manage", Organization),
    PurchaseOrderRead => ("procurement.po.read", Organization),
    PurchaseOrderDraft => ("procurement.po.draft", Organization),
    PurchaseOrderApprove => ("procurement.po.approve", Organization),
    ReplenishmentRun => ("planning.replenishment.run", Organization),
    SuggestionApprove => ("planning.suggestion.approve", Organization),
    ImportStage => ("imports.stage", Organization),
    ImportApprove => ("imports.approve", Organization),
    ImportCommit => ("imports.commit", Organization),
    AccountsRead => ("accounts.read", Organization),
    CustomersBlock => ("customers.block", Organization),
    CustomersRead => ("customers.read", Branch),
    CustomersManage => ("customers.manage", Branch),
    CustomersHold => ("customers.hold", Branch),
    CustomersCreditManage => ("customers.credit.manage", Organization),
    CustomersCreditApprove => ("customers.credit.approve", Organization),
    FinanceRead => ("finance.read", Organization),
    FinanceManage => ("finance.manage", Organization),
    FinanceApprove => ("finance.approve", Organization),
    FinanceCounter => ("finance.counter", Branch),
    FinancePaymentAccountsManage => ("finance.payment_accounts.manage", Branch),
    FinanceTillClose => ("finance.till.close", Branch),
    FinanceRefundRequest => ("finance.refund.request", Branch),
    FinanceRefundApproveCash => ("finance.refund.approve_cash", Branch),
    FinanceCollections => ("finance.collections", Organization),
    FinanceCreditNoteRaise => ("finance.credit_note.raise", Branch),
    PriceQuote => ("pricing.quote", Branch),
    PriceOverride => ("pricing.override", Branch),
    OrderCreate => ("sales.order.create", Branch),
    OrderConfirm => ("sales.order.confirm", Branch),
    OrderApproveException => ("sales.order.approve_exception", Branch),
    CallbackManage => ("sales.callback.manage", Branch),
    StockRead => ("inventory.stock.read", Branch),
    BatchRead => ("inventory.batch.read", Branch),
    StockReserve => ("inventory.reserve", Branch),
    IssuePost => ("inventory.issue.post", Branch),
    Pick => ("inventory.pick", Branch),
    DispatchPost => ("inventory.dispatch.post", Branch),
    ReceivePost => ("inventory.receive.post", Branch),
    QualityRelease => ("inventory.quality.release", Branch),
    // Warehouse plan Phase 4: the second person of a release or rejection.
    QualityConfirm => ("inventory.quality.confirm", Branch),
    CountPost => ("inventory.count.post", Branch),
    CountApprove => ("inventory.count.approve", Branch),
    AdjustPost => ("inventory.adjust.post", Branch),
    WriteOffPost => ("inventory.writeoff.post", Branch),
    ReorderRulesManage => ("inventory.rules.manage", Branch),
    TransferRequest => ("transfers.request", Branch),
    TransferApprove => ("transfers.approve", Branch),
    TransferDispatch => ("transfers.dispatch", Branch),
    TransferReceive => ("transfers.receive", Branch),
    WarehouseBinsManage => ("warehouse.bins.manage", Branch),
    WarehouseLabelsPrint => ("warehouse.labels.print", Branch),
    WarehouseStockMove => ("warehouse.stock.move", Branch),
    WarehouseProductsFlag => ("warehouse.products.flag", Organization),
    FinancePaymentCheckerManage => ("finance.payment_checker.manage", Organization),
    FinancePaymentCheckerApprove => ("finance.payment_checker.approve", Organization),
    CustomersPaymentConfirm => ("customers.payment.confirm", Branch),
    CustomersPaymentCheck => ("customers.payment.check", Branch),
    CustomersBalanceUse => ("customers.balance.use", Branch),
    CustomersBalanceApprove => ("customers.balance.approve", Branch),
    CustomersBalanceOverride => ("customers.balance.override", Branch),
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown permission code '{0}'")]
pub struct UnknownPermission(pub String);

/// Where a member may exercise branch-scoped permissions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchScope {
    /// Every branch of the organization, including ones created later.
    All,
    /// Only these branches. May be empty (organization-level roles only).
    Only(BTreeSet<BranchId>),
}

impl BranchScope {
    pub fn includes(&self, branch: BranchId) -> bool {
        match self {
            BranchScope::All => true,
            BranchScope::Only(set) => set.contains(&branch),
        }
    }
}

/// Why an access check failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccessDenied {
    #[error("missing permission {0}")]
    MissingPermission(Permission),
    #[error("{0} is branch-scoped; a branch must be specified")]
    BranchRequired(Permission),
    #[error("no access to this branch")]
    BranchNotGranted,
}

/// The effective access of one active membership: union of its roles' permissions plus
/// its branch scope. Built fresh for every request; never cached across requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    permissions: BTreeSet<Permission>,
    branches: BranchScope,
}

impl Access {
    pub fn new(permissions: impl IntoIterator<Item = Permission>, branches: BranchScope) -> Self {
        Self {
            permissions: permissions.into_iter().collect(),
            branches,
        }
    }

    pub fn permissions(&self) -> &BTreeSet<Permission> {
        &self.permissions
    }

    pub fn branch_scope(&self) -> &BranchScope {
        &self.branches
    }

    pub fn has(&self, permission: Permission) -> bool {
        self.permissions.contains(&permission)
    }

    /// Organization-scoped check. Branch-scoped permissions must use [`Access::require_at`].
    pub fn require(&self, permission: Permission) -> Result<(), AccessDenied> {
        if permission.scope() == PermissionScope::Branch {
            return Err(AccessDenied::BranchRequired(permission));
        }
        if self.has(permission) {
            Ok(())
        } else {
            Err(AccessDenied::MissingPermission(permission))
        }
    }

    /// Check a permission at a branch. Organization-scoped permissions ignore the branch.
    pub fn require_at(&self, permission: Permission, branch: BranchId) -> Result<(), AccessDenied> {
        if !self.has(permission) {
            return Err(AccessDenied::MissingPermission(permission));
        }
        if permission.scope() == PermissionScope::Branch && !self.branches.includes(branch) {
            return Err(AccessDenied::BranchNotGranted);
        }
        Ok(())
    }

    /// Holds a branch-scoped permission at one granted branch at least (or an
    /// organization-scoped one): for records shared across branches, such as customers.
    pub fn require_somewhere(&self, permission: Permission) -> Result<(), AccessDenied> {
        if !self.has(permission) {
            return Err(AccessDenied::MissingPermission(permission));
        }
        match (&self.branches, permission.scope()) {
            (BranchScope::Only(set), PermissionScope::Branch) if set.is_empty() => {
                Err(AccessDenied::BranchNotGranted)
            }
            _ => Ok(()),
        }
    }

    /// Whether the member can see this branch at all.
    pub fn can_access_branch(&self, branch: BranchId) -> bool {
        self.branches.includes(branch)
    }

    /// Branch-scoped permissions usable at `branch` (empty if the branch is not granted).
    pub fn permissions_at(&self, branch: BranchId) -> Vec<Permission> {
        if !self.branches.includes(branch) {
            return Vec::new();
        }
        self.permissions
            .iter()
            .copied()
            .filter(|p| p.scope() == PermissionScope::Branch)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch() -> BranchId {
        BranchId::new()
    }

    #[test]
    fn codes_round_trip_and_are_unique() {
        let mut seen = BTreeSet::new();
        for p in Permission::ALL {
            assert_eq!(p.code().parse::<Permission>(), Ok(*p));
            assert!(seen.insert(p.code()), "duplicate code {}", p.code());
        }
        assert!("nope.nothing".parse::<Permission>().is_err());
    }

    #[test]
    fn branch_permission_requires_granted_branch() {
        let granted = branch();
        let other = branch();
        let access = Access::new(
            [Permission::OrderConfirm],
            BranchScope::Only([granted].into()),
        );
        assert_eq!(access.require_at(Permission::OrderConfirm, granted), Ok(()));
        assert_eq!(
            access.require_at(Permission::OrderConfirm, other),
            Err(AccessDenied::BranchNotGranted)
        );
    }

    #[test]
    fn somewhere_needs_one_granted_branch_for_branch_permissions() {
        let one = Access::new(
            [Permission::CustomersRead],
            BranchScope::Only([branch()].into()),
        );
        assert_eq!(one.require_somewhere(Permission::CustomersRead), Ok(()));
        let none = Access::new(
            [Permission::CustomersRead],
            BranchScope::Only(BTreeSet::new()),
        );
        assert_eq!(
            none.require_somewhere(Permission::CustomersRead),
            Err(AccessDenied::BranchNotGranted)
        );
        let org = Access::new(
            [Permission::CustomersBlock],
            BranchScope::Only(BTreeSet::new()),
        );
        assert_eq!(org.require_somewhere(Permission::CustomersBlock), Ok(()));
        assert_eq!(
            one.require_somewhere(Permission::CustomersManage),
            Err(AccessDenied::MissingPermission(Permission::CustomersManage))
        );
    }

    #[test]
    fn branch_grant_without_permission_is_not_enough() {
        let b = branch();
        let access = Access::new([Permission::StockRead], BranchScope::All);
        assert_eq!(
            access.require_at(Permission::OrderConfirm, b),
            Err(AccessDenied::MissingPermission(Permission::OrderConfirm))
        );
    }

    #[test]
    fn branch_permission_cannot_be_checked_without_a_branch() {
        let access = Access::new([Permission::OrderConfirm], BranchScope::All);
        assert_eq!(
            access.require(Permission::OrderConfirm),
            Err(AccessDenied::BranchRequired(Permission::OrderConfirm))
        );
    }

    #[test]
    fn organization_permission_ignores_branch_scope() {
        let access = Access::new([Permission::UserManage], BranchScope::Only(BTreeSet::new()));
        assert_eq!(access.require(Permission::UserManage), Ok(()));
        assert_eq!(access.require_at(Permission::UserManage, branch()), Ok(()));
        assert!(!access.can_access_branch(branch()));
    }

    #[test]
    fn all_branches_scope_includes_any_branch() {
        let access = Access::new([Permission::StockRead], BranchScope::All);
        assert!(access.can_access_branch(branch()));
        assert_eq!(access.permissions_at(branch()), vec![Permission::StockRead]);
    }

    #[test]
    fn permissions_at_lists_only_branch_scoped_permissions() {
        let b = branch();
        let access = Access::new(
            [Permission::AuditRead, Permission::StockRead],
            BranchScope::Only([b].into()),
        );
        assert_eq!(access.permissions_at(b), vec![Permission::StockRead]);
        assert!(access.permissions_at(branch()).is_empty());
    }
}
