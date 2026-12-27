//! Names for what procurement records point at: people, SKUs, suppliers, locations and
//! orders, so screens show who and what instead of IDs.
//!
//! Callers pass records they have already read through a use case that checked their
//! permission. Only the IDs in those records are named, so this never reveals a record the
//! caller could not reach; a person's display name is shown to whoever can read a record
//! they acted on, as the audit trail already does.

use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::costing::CostChange;
use crate::ports::names::{NameRequest, NameStore, Names};
use crate::ports::procurement::{PurchaseOrder, SupplierItem};
use crate::ports::receiving::{GoodsReceipt, QualityDecision};
use crate::ports::settings::SettingProposal;
use crate::ports::transfers::{Transfer, TransferSummary};

pub async fn for_orders<S: NameStore>(
    store: &S,
    principal: &Principal,
    orders: &[PurchaseOrder],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    for o in orders {
        request.suppliers.insert(o.supplier_id);
        request.users.extend([o.created_by, o.updated_by]);
        request.users.extend(
            [o.submitted_by, o.approved_by, o.issued_by, o.ended_by]
                .into_iter()
                .flatten(),
        );
        request.skus.extend(o.lines.iter().map(|l| l.sku_id));
    }
    fetch(store, principal, &request).await
}

/// Also names each receipt's order and that order's supplier.
pub async fn for_receipts<S: NameStore>(
    store: &S,
    principal: &Principal,
    receipts: &[GoodsReceipt],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    for r in receipts {
        request.orders.insert(r.purchase_order_id);
        request.locations.insert(r.location_id);
        request.users.extend([r.created_by, r.updated_by]);
        request.users.extend(r.posted_by);
        request.skus.extend(r.lines.iter().map(|l| l.sku_id));
    }
    fetch(store, principal, &request).await
}

/// The people, SKUs and locations of transfers.
pub async fn for_transfers<S: NameStore>(
    store: &S,
    principal: &Principal,
    transfers: &[&Transfer],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    for t in transfers {
        request.users.extend([t.created_by, t.updated_by]);
        request.users.extend(
            [
                t.submitted_by,
                t.decided_by,
                t.cancelled_by,
                t.dispatched_by,
                t.received_by,
            ]
            .into_iter()
            .flatten(),
        );
        request
            .users
            .extend(t.resolutions.iter().map(|r| r.resolved_by));
        request.skus.extend(t.lines.iter().map(|l| l.sku_id));
        request.locations.extend(
            t.lines
                .iter()
                .flat_map(|l| &l.picks)
                .map(|p| p.from_location_id),
        );
        request.locations.extend(t.receiving_location_id);
    }
    fetch(store, principal, &request).await
}

/// The people who drafted transfers in a list.
pub async fn for_transfer_list<S: NameStore>(
    store: &S,
    principal: &Principal,
    transfers: &[TransferSummary],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    request.users.extend(transfers.iter().map(|t| t.created_by));
    fetch(store, principal, &request).await
}

pub async fn for_decisions<S: NameStore>(
    store: &S,
    principal: &Principal,
    decisions: &[QualityDecision],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    request.users.extend(decisions.iter().map(|d| d.decided_by));
    fetch(store, principal, &request).await
}

pub async fn for_supplier_items<S: NameStore>(
    store: &S,
    principal: &Principal,
    items: &[SupplierItem],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    request.skus.extend(items.iter().map(|i| i.sku_id));
    fetch(store, principal, &request).await
}

/// The people on governed-setting proposals: who drafted, edited, submitted and decided.
pub async fn for_proposals<S: NameStore>(
    store: &S,
    principal: &Principal,
    proposals: &[&SettingProposal],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    for p in proposals {
        request.users.extend([p.created_by, p.updated_by]);
        request
            .users
            .extend([p.submitted_by, p.decided_by].into_iter().flatten());
    }
    fetch(store, principal, &request).await
}

/// Who posted each cost change (the receipt's poster or the reversal's).
pub async fn for_cost_changes<S: NameStore>(
    store: &S,
    principal: &Principal,
    changes: &[CostChange],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    request.users.extend(changes.iter().map(|c| c.changed_by));
    fetch(store, principal, &request).await
}

/// The people and SKUs of sales orders.
pub async fn for_sales_orders<S: NameStore>(
    store: &S,
    principal: &Principal,
    orders: &[&crate::ports::sales_orders::SalesOrder],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    for o in orders {
        request
            .users
            .extend([o.created_by, o.updated_by, o.salesperson()]);
        request.users.extend(o.received_by);
        request
            .users
            .extend([o.confirmed_by, o.cancelled_by].into_iter().flatten());
        for e in &o.exceptions {
            request.users.insert(e.requested_by);
            request.users.extend(e.decided_by);
        }
        request.skus.extend(o.lines.iter().map(|l| l.sku_id));
    }
    fetch(store, principal, &request).await
}

/// The people and SKUs of one order as its reader sees it: the order's own, its files'
/// uploaders and its calls' agents.
pub async fn for_order_view<S: NameStore>(
    store: &S,
    principal: &Principal,
    view: &crate::sales_orders::OrderView,
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    let o = &view.order;
    request
        .users
        .extend([o.created_by, o.updated_by, o.salesperson()]);
    request.users.extend(o.received_by);
    request
        .users
        .extend([o.confirmed_by, o.cancelled_by].into_iter().flatten());
    for e in &o.exceptions {
        request.users.insert(e.requested_by);
        request.users.extend(e.decided_by);
    }
    request
        .users
        .extend(view.attachments.iter().map(|a| a.uploaded_by));
    request.users.extend(view.calls.iter().map(|c| c.agent_id));
    request.skus.extend(o.lines.iter().map(|l| l.sku_id));
    fetch(store, principal, &request).await
}

/// The people and SKUs of pick lists.
pub async fn for_pick_lists<S: NameStore>(
    store: &S,
    principal: &Principal,
    lists: &[&crate::ports::fulfilment::PickList],
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    for l in lists {
        request.users.insert(l.created_by);
        for line in &l.lines {
            request.skus.insert(line.sku_id);
            request.users.extend(line.picked_by);
        }
    }
    fetch(store, principal, &request).await
}

/// The SKUs named by IDs the caller already read through a checked use case.
pub async fn for_skus<S: NameStore>(
    store: &S,
    principal: &Principal,
    skus: impl IntoIterator<Item = medina_domain::shared::ids::SkuId>,
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    request.skus.extend(skus);
    fetch(store, principal, &request).await
}

/// People, SKUs and locations named by IDs the caller already read through a checked use
/// case (warehouse Phase 4: reviews, the QA queue, pallets, exceptions).
pub async fn for_ids<S: NameStore>(
    store: &S,
    principal: &Principal,
    users: impl IntoIterator<Item = medina_domain::shared::ids::UserId>,
    skus: impl IntoIterator<Item = medina_domain::shared::ids::SkuId>,
    locations: impl IntoIterator<Item = medina_domain::shared::ids::LocationId>,
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    request.users.extend(users);
    request.skus.extend(skus);
    request.locations.extend(locations);
    fetch(store, principal, &request).await
}

/// The people named by IDs the caller already read through a checked use case.
pub async fn for_users<S: NameStore>(
    store: &S,
    principal: &Principal,
    users: impl IntoIterator<Item = medina_domain::shared::ids::UserId>,
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    request.users.extend(users);
    fetch(store, principal, &request).await
}

async fn fetch<S: NameStore>(
    store: &S,
    principal: &Principal,
    request: &NameRequest,
) -> AppResult<Names> {
    if *request == NameRequest::default() {
        return Ok(Names::default());
    }
    let names = store.names(principal.organization_id(), request).await?;
    complete(request, &names)?;
    Ok(names)
}

/// Every record a record points at exists in its organization (foreign keys), so a missing
/// name is a fault, never shown as a blank.
fn complete(request: &NameRequest, names: &Names) -> AppResult<()> {
    fn check<K: Ord + std::hash::Hash + std::fmt::Debug, V>(
        kind: &str,
        wanted: impl IntoIterator<Item = K>,
        found: &std::collections::HashMap<K, V>,
    ) -> AppResult<()> {
        match wanted.into_iter().find(|k| !found.contains_key(k)) {
            Some(k) => Err(AppError::internal(format!("no name for {kind} {k:?}"))),
            None => Ok(()),
        }
    }
    check("user", request.users.iter().copied(), &names.users)?;
    check("SKU", request.skus.iter().copied(), &names.skus)?;
    check(
        "location",
        request.locations.iter().copied(),
        &names.locations,
    )?;
    check("order", request.orders.iter().copied(), &names.orders)?;
    let order_suppliers = request
        .orders
        .iter()
        .filter_map(|o| names.orders.get(o).map(|n| n.supplier_id));
    check(
        "supplier",
        request.suppliers.iter().copied().chain(order_suppliers),
        &names.suppliers,
    )
}

/// The people and SKUs of a warehouse order (packing, delivery note).
pub async fn for_warehouse_order<S: NameStore>(
    store: &S,
    principal: &Principal,
    order: &crate::ports::delivery::WarehouseOrder,
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    request.skus.extend(order.lines.iter().map(|l| l.sku_id));
    request
        .users
        .extend(order.packs.iter().map(|p| p.packed_by));
    fetch(store, principal, &request).await
}

/// The people of a delivery run.
pub async fn for_delivery_run<S: NameStore>(
    store: &S,
    principal: &Principal,
    run: &crate::ports::delivery::DeliveryRun,
) -> AppResult<Names> {
    let mut request = NameRequest::default();
    request.users.insert(run.created_by);
    request.users.extend(run.dispatched_by);
    request
        .users
        .extend(run.stops.iter().filter_map(|s| s.recorded_by));
    fetch(store, principal, &request).await
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use std::collections::BTreeSet;

    use medina_domain::catalogue::naming::StockCode;
    use medina_domain::identity::{Access, BranchScope};
    use medina_domain::inventory::{ExpiryPrecision, StockBucket};
    use medina_domain::procurement::order::PurchaseOrderStatus;
    use medina_domain::procurement::quality::QualityOutcome;
    use medina_domain::procurement::receipt::ReceiptStatus;
    use medina_domain::shared::ids::{
        BranchId, GoodsReceiptId, LocationId, OrganizationId, PostingId, PurchaseOrderId,
        QualityDecisionId, SkuId, SkuUomId, SupplierId, SupplierItemId, UserId,
    };
    use time::OffsetDateTime;

    use super::*;
    use crate::ports::names::{CodeName, OrderName, SkuName};
    use crate::ports::procurement::PurchaseOrderLine;
    use crate::ports::receiving::ReceiptLine;

    fn principal() -> Principal {
        Principal::for_tests(Access::new([], BranchScope::Only(BTreeSet::new())))
    }

    fn asked(store: &FakeNames) -> Vec<NameRequest> {
        store.asked.lock().expect("lock").clone()
    }

    fn order_line(sku: SkuId) -> PurchaseOrderLine {
        PurchaseOrderLine {
            line_no: 1,
            sku_id: sku,
            supplier_item_id: SupplierItemId::new(),
            sku_uom_id: SkuUomId::new(),
            unit_code: "box".into(),
            conversion_version: 1,
            numerator: 10,
            denominator: 1,
            quantity: 1,
            base_quantity: 10,
            unit_price: None,
            received_quantity: 0,
            bonus_quantity: 0,
        }
    }

    fn receipt_line(sku: SkuId) -> ReceiptLine {
        ReceiptLine {
            line_no: 1,
            order_line_no: 1,
            sku_id: sku,
            unit_code: "box".into(),
            quantity: 1,
            bonus_quantity: 0,
            lot_number: "L1".into(),
            expires_on: OffsetDateTime::UNIX_EPOCH.date(),
            expiry_precision: ExpiryPrecision::Day,
            manufactured_on: None,
            unit_price: None,
            batch_id: None,
            cost: None,
            received_base_quantity: 0,
            released_base_quantity: 0,
            held_base_quantity: 0,
            rejected_base_quantity: 0,
            on_hold_base_quantity: 0,
            in_quarantine_base_quantity: 0,
        }
    }

    #[tokio::test]
    async fn an_order_asks_for_each_person_its_supplier_and_its_skus() {
        let people: Vec<UserId> = (0..6).map(|_| UserId::new()).collect();
        let skus = [SkuId::new(), SkuId::new()];
        let supplier = SupplierId::new();
        let now = OffsetDateTime::UNIX_EPOCH;
        let order = PurchaseOrder {
            id: PurchaseOrderId::new(),
            number: 1,
            supplier_id: supplier,
            branch_id: BranchId::new(),
            status: PurchaseOrderStatus::Cancelled,
            expected_on: None,
            notes: None,
            lines: skus.iter().map(|s| order_line(*s)).collect(),
            created_by: people[0],
            created_at: now,
            updated_by: people[1],
            updated_at: now,
            submitted_by: Some(people[2]),
            submitted_at: Some(now),
            approved_by: Some(people[3]),
            approved_at: Some(now),
            return_comment: None,
            issue_method: None,
            issue_reference: None,
            issued_by: Some(people[4]),
            issued_at: Some(now),
            ended_by: Some(people[5]),
            ended_at: Some(now),
            end_reason: Some("Ordered twice".into()),
            version: 1,
        };
        let store = FakeNames::default();
        for_orders(&store, &principal(), &[order])
            .await
            .expect("names");
        assert_eq!(
            asked(&store),
            [NameRequest {
                users: people.into_iter().collect(),
                skus: skus.into(),
                suppliers: [supplier].into(),
                ..NameRequest::default()
            }]
        );
    }

    #[tokio::test]
    async fn a_receipt_asks_for_its_order_location_people_and_skus() {
        let people = [UserId::new(), UserId::new(), UserId::new()];
        let sku = SkuId::new();
        let (order, location) = (PurchaseOrderId::new(), LocationId::new());
        let now = OffsetDateTime::UNIX_EPOCH;
        let receipt = GoodsReceipt {
            id: GoodsReceiptId::new(),
            number: 1,
            purchase_order_id: order,
            branch_id: BranchId::new(),
            location_id: location,
            supplier_document: "INV-1".into(),
            received_on: now.date(),
            notes: None,
            status: ReceiptStatus::Posted,
            lines: vec![receipt_line(sku)],
            landed_costs: vec![],
            posting_id: Some(PostingId::new()),
            posted_by: Some(people[2]),
            posted_at: Some(now),
            created_by: people[0],
            created_at: now,
            updated_by: people[1],
            updated_at: now,
            version: 1,
        };
        let store = FakeNames::default();
        for_receipts(&store, &principal(), &[receipt])
            .await
            .expect("names");
        assert_eq!(
            asked(&store),
            [NameRequest {
                users: people.into(),
                skus: [sku].into(),
                locations: [location].into(),
                orders: [order].into(),
                ..NameRequest::default()
            }]
        );
    }

    #[tokio::test]
    async fn decisions_ask_for_who_decided_and_items_for_their_skus() {
        let verifier = UserId::new();
        let decision = QualityDecision {
            id: QualityDecisionId::new(),
            goods_receipt_id: GoodsReceiptId::new(),
            receipt_line_no: 1,
            branch_id: BranchId::new(),
            outcome: QualityOutcome::Release,
            from_bucket: StockBucket::Quarantine,
            bucket: StockBucket::Available,
            quantity: 1,
            unit_code: "box".into(),
            base_quantity: 10,
            reason: None,
            posting_id: PostingId::new(),
            decided_by: verifier,
            decided_at: OffsetDateTime::UNIX_EPOCH,
            review_id: None,
        };
        let store = FakeNames::default();
        for_decisions(&store, &principal(), &[decision])
            .await
            .expect("names");
        let sku = SkuId::new();
        let item = SupplierItem {
            id: SupplierItemId::new(),
            supplier_id: SupplierId::new(),
            sku_id: sku,
            unit_code: "box".into(),
            supplier_item_code: None,
            preferred: false,
            active: true,
            version: 1,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        };
        for_supplier_items(&store, &principal(), &[item])
            .await
            .expect("names");
        assert_eq!(
            asked(&store),
            [
                NameRequest {
                    users: [verifier].into(),
                    ..NameRequest::default()
                },
                NameRequest {
                    skus: [sku].into(),
                    ..NameRequest::default()
                },
            ]
        );
    }

    #[tokio::test]
    async fn nothing_to_name_asks_nothing() {
        let store = FakeNames::default();
        let names = for_orders(&store, &principal(), &[]).await.expect("names");
        assert_eq!(names, Names::default());
        assert!(asked(&store).is_empty());
    }

    /// Names everything asked for, unless told to forget one kind; records what was asked.
    #[derive(Default)]
    struct FakeNames {
        asked: Mutex<Vec<NameRequest>>,
        forget: Option<&'static str>,
        order_supplier: Option<SupplierId>,
    }

    impl NameStore for FakeNames {
        async fn names(&self, _: OrganizationId, request: &NameRequest) -> AppResult<Names> {
            self.asked.lock().expect("lock").push(request.clone());
            let skip = |kind| self.forget == Some(kind);
            let code_name = || CodeName {
                code: "C".into(),
                name: "N".into(),
            };
            let order_supplier = self.order_supplier.unwrap_or_default();
            let mut suppliers: HashMap<_, _> = request
                .suppliers
                .iter()
                .map(|s| (*s, code_name()))
                .collect();
            if self.order_supplier.is_none() {
                suppliers.insert(order_supplier, code_name());
            }
            Ok(Names {
                users: if skip("user") {
                    HashMap::new()
                } else {
                    request
                        .users
                        .iter()
                        .map(|u| (*u, "Someone".into()))
                        .collect()
                },
                skus: if skip("sku") {
                    HashMap::new()
                } else {
                    request
                        .skus
                        .iter()
                        .map(|s| {
                            (
                                *s,
                                SkuName {
                                    stock_code: StockCode::from_sequence(1).expect("code"),
                                    display_label: "Thing".into(),
                                },
                            )
                        })
                        .collect()
                },
                suppliers: if skip("supplier") {
                    HashMap::new()
                } else {
                    suppliers
                },
                locations: if skip("location") {
                    HashMap::new()
                } else {
                    request
                        .locations
                        .iter()
                        .map(|l| (*l, code_name()))
                        .collect()
                },
                orders: if skip("order") {
                    HashMap::new()
                } else {
                    request
                        .orders
                        .iter()
                        .map(|o| {
                            (
                                *o,
                                OrderName {
                                    number: 1,
                                    supplier_id: order_supplier,
                                },
                            )
                        })
                        .collect()
                },
            })
        }
    }

    fn request() -> NameRequest {
        NameRequest {
            users: [UserId::new()].into(),
            skus: [SkuId::new()].into(),
            suppliers: [SupplierId::new()].into(),
            locations: [medina_domain::shared::ids::LocationId::new()].into(),
            orders: [PurchaseOrderId::new()].into(),
        }
    }

    #[tokio::test]
    async fn a_missing_name_is_a_fault() {
        for kind in ["user", "sku", "supplier", "location", "order"] {
            let store = FakeNames {
                forget: Some(kind),
                ..FakeNames::default()
            };
            let request = request();
            let names = store
                .names(OrganizationId::new(), &request)
                .await
                .expect("names");
            let err = complete(&request, &names).expect_err(kind);
            assert!(matches!(err, AppError::Internal(_)), "{kind}: {err:?}");
        }
        let store = FakeNames::default();
        let request = request();
        let names = store
            .names(OrganizationId::new(), &request)
            .await
            .expect("names");
        complete(&request, &names).expect("all named");
    }

    #[tokio::test]
    async fn an_order_needs_its_supplier_named() {
        // The store names the order but not the supplier it points at.
        let store = FakeNames {
            order_supplier: Some(SupplierId::new()),
            ..FakeNames::default()
        };
        let request = NameRequest {
            orders: [PurchaseOrderId::new()].into(),
            ..NameRequest::default()
        };
        let names = store
            .names(OrganizationId::new(), &request)
            .await
            .expect("names");
        let err = complete(&request, &names).expect_err("supplier missing");
        assert!(format!("{err:?}").contains("supplier"), "{err:?}");
    }
}
