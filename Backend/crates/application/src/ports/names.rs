//! Names for the records a procurement record points at, so a screen can show "Approved by
//! Dev Director" and "SKU-000004 Synthamox 500 mg" without one lookup per row, and without
//! the reader needing the permission to read those records themselves.

use std::collections::{BTreeSet, HashMap};

use medina_domain::catalogue::naming::StockCode;
use medina_domain::shared::ids::{
    LocationId, OrganizationId, PurchaseOrderId, SkuId, SupplierId, UserId,
};

use crate::error::AppResult;

/// The IDs to name, all within one organization.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameRequest {
    pub users: BTreeSet<UserId>,
    pub skus: BTreeSet<SkuId>,
    pub suppliers: BTreeSet<SupplierId>,
    pub locations: BTreeSet<LocationId>,
    pub orders: BTreeSet<PurchaseOrderId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkuName {
    pub stock_code: StockCode,
    pub display_label: String,
}

/// A supplier or location: the code people type and the name they read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeName {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderName {
    pub number: i64,
    pub supplier_id: SupplierId,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    /// Display names of the organization's members.
    pub users: HashMap<UserId, String>,
    pub skus: HashMap<SkuId, SkuName>,
    pub suppliers: HashMap<SupplierId, CodeName>,
    pub locations: HashMap<LocationId, CodeName>,
    pub orders: HashMap<PurchaseOrderId, OrderName>,
}

/// Lookups for building responses, after [`crate::names`] has checked every requested ID
/// was named.
impl Names {
    pub fn user(&self, id: UserId) -> String {
        self.users.get(&id).cloned().unwrap_or_default()
    }

    pub fn user_opt(&self, id: Option<UserId>) -> Option<String> {
        id.map(|u| self.user(u))
    }

    /// `(stock code, label)`, as `("SKU-000004", "Synthamox 500 mg capsule")`.
    pub fn sku(&self, id: SkuId) -> (String, String) {
        self.skus
            .get(&id)
            .map(|s| (s.stock_code.to_string(), s.display_label.clone()))
            .unwrap_or_default()
    }

    pub fn supplier(&self, id: SupplierId) -> CodeName {
        self.suppliers.get(&id).cloned().unwrap_or_default()
    }

    pub fn location(&self, id: LocationId) -> CodeName {
        self.locations.get(&id).cloned().unwrap_or_default()
    }

    pub fn order(&self, id: PurchaseOrderId) -> Option<&OrderName> {
        self.orders.get(&id)
    }
}

pub trait NameStore: Send + Sync {
    /// The names of the requested records of `organization`, and of the supplier of each
    /// requested order. A record of another organization is left out.
    fn names(
        &self,
        organization: OrganizationId,
        request: &NameRequest,
    ) -> impl Future<Output = AppResult<Names>> + Send;
}
