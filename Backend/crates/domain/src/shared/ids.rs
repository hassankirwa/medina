//! Typed identifiers so a branch ID cannot be passed where a location ID is expected.

/// Declares a UUID-backed identifier newtype.
#[macro_export]
macro_rules! typed_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, ::serde::Serialize, ::serde::Deserialize)]
        #[serde(transparent)]
        pub struct $name(::uuid::Uuid);

        impl $name {
            /// New time-ordered (v7) identifier.
            pub fn new() -> Self {
                Self(::uuid::Uuid::now_v7())
            }
            pub const fn from_uuid(id: ::uuid::Uuid) -> Self {
                Self(id)
            }
            pub const fn as_uuid(&self) -> ::uuid::Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

typed_id!(
    /// Durable background job.
    JobId
);
typed_id!(
    /// Tenant boundary. Medina is the initial organization.
    OrganizationId
);
typed_id!(
    /// Main warehouse or branch.
    BranchId
);
typed_id!(
    /// Stock-holding place inside a branch (warehouse, store, bin, transit).
    LocationId
);
typed_id!(
    /// Medina user account (linked to an identity-provider subject).
    UserId
);
typed_id!(
    /// A user's membership of one organization.
    MembershipId
);
typed_id!(
    /// Append-only audit event.
    AuditEventId
);

typed_id!(
    /// Active ingredient (e.g. amoxicillin). Shared by many formulations.
    IngredientId
);
typed_id!(
    /// Company that makes a product. Not the same as a supplier.
    ManufacturerId
);
typed_id!(
    /// Commercial brand name. A brand alone never identifies stock.
    BrandId
);
typed_id!(
    /// Ingredients with exact strengths, dosage form, route and release type.
    FormulationId
);
typed_id!(
    /// A specific manufacturer's product (branded or generic-labelled).
    ProductId
);
typed_id!(
    /// Stock-keeping unit: one stocked presentation of a product.
    SkuId
);
typed_id!(
    /// Possible-duplicate flag between two catalogue records.
    DuplicateFlagId
);
typed_id!(
    /// One version of a SKU's unit of measure and its factor to the base unit.
    SkuUomId
);
typed_id!(
    /// A barcode printed on one unit of a SKU.
    BarcodeId
);
typed_id!(
    /// A search alias of an ingredient, brand, product or SKU.
    AliasId
);
typed_id!(
    /// One staged import file and its raw rows (increment 2d).
    ImportRunId
);
typed_id!(
    /// A reviewed meaning of one dosage-form wording in imported lists (increment 2d).
    FormMappingId
);
typed_id!(
    /// One long import step (draft, submit, approve) queued for the worker (increment 2d).
    ImportStepId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_uuid() {
        let id = JobId::new();
        assert_eq!(JobId::from_uuid(id.as_uuid()), id);
    }
}

typed_id!(
    /// One manufacturer lot of one SKU (increment 3).
    BatchId
);
typed_id!(
    /// One posted stock change (increment 3).
    PostingId
);
typed_id!(
    /// A supplier (increment 7).
    SupplierId
);
typed_id!(
    /// A contact person at a supplier (increment 7).
    SupplierContactId
);
typed_id!(
    /// One SKU a supplier sells, in one purchase unit (increment 7).
    SupplierItemId
);
typed_id!(
    /// An order to a supplier for one receiving site (increment 7).
    PurchaseOrderId
);
typed_id!(
    /// One attempt to email a purchase order with its PDF (plan purchase-order-documents C.1).
    PurchaseOrderEmailId
);
typed_id!(
    /// What arrived against one purchase order (increment 7).
    GoodsReceiptId
);

typed_id!(
    /// A verifier's release or hold of part of a receipt line (increment 7.4).
    QualityDecisionId
);
typed_id!(
    /// A release or rejection one person signed for a second to confirm (warehouse Phase 4).
    QualityReviewId
);
typed_id!(
    /// A pallet or case, by its SSCC (warehouse Phase 4).
    HandlingUnitId
);
typed_id!(
    /// Something wrong at receiving for buying or QA to decide (warehouse plan 11.6).
    ReceivingExceptionId
);
typed_id!(
    /// A product category of one organization (products module phase 1).
    ProductCategoryId
);
typed_id!(
    /// A proposed change to a governed setting (ADR 0007); approved, it is a version.
    SettingProposalId
);
typed_id!(
    /// One change of a SKU's weighted-average cost (BD-07).
    CostChangeId
);
typed_id!(
    /// A list of selling prices: the organization's own in phase 2; branch and customer lists
    /// later.
    PriceListId
);
typed_id!(
    /// A request to change one SKU's prices, approved by a second person (BD-42).
    PriceChangeId
);
typed_id!(
    /// One price of a SKU at a level and in a unit, in force from its effective date.
    SkuPriceId
);
typed_id!(
    /// A main → branch stock transfer (ADR 0014).
    TransferId
);
typed_id!(
    /// A resolution of a transfer's short quantity: found or lost.
    TransferResolutionId
);
typed_id!(
    /// One change of a branch's own average cost of a SKU.
    BranchCostChangeId
);
typed_id!(
    /// A stock count (stock take) at one site (ADR 0018).
    StockCountId
);
typed_id!(
    /// One line of a stock count's sheet: a location, SKU, batch and bucket.
    StockCountLineId
);
typed_id!(
    /// A customer: a pharmacy, clinic, hospital or the counter's walk-in account.
    CustomerId
);
typed_id!(
    /// A person to call at a customer.
    CustomerContactId
);
typed_id!(
    /// A place a customer's orders are delivered to.
    CustomerAddressId
);
typed_id!(
    /// A scan kept with a customer: a licence, a signed agreement.
    CustomerDocumentId
);
typed_id!(
    /// A delivery route of a branch (M2 Nyali), served on set days.
    DeliveryRouteId
);
typed_id!(
    /// One customer list file as checked, and as applied.
    CustomerImportRunId
);
typed_id!(
    /// A request to change a customer's credit limit (CLR-00001), approved by a second person.
    CreditLimitRequestId
);
typed_id!(
    /// A customer's balance and age bands as recorded on a date.
    CustomerBalanceId
);
typed_id!(
    /// One customer balance file as checked, and as applied.
    BalanceUploadRunId
);
typed_id!(
    /// A claim on stock of one batch at one location for one document line (ADR 0015).
    ReservationId
);
typed_id!(
    /// A customer's sales order (SO-00001), from any channel.
    SalesOrderId
);
typed_id!(
    /// A reason an order waits for a second person: a price, the credit limit, the licence.
    OrderExceptionId
);
typed_id!(
    /// A file kept with a sales order: the customer's PO, a photo of a WhatsApp request.
    SalesOrderAttachmentId
);
typed_id!(
    /// A telesales call record (CALL-00001), entered by hand.
    CallId
);
typed_id!(
    /// A promise to call a customer back at a set time.
    CallbackId
);
typed_id!(
    /// A pick list (PL-00001): confirmed orders of one site to pick into dispatch staging.
    PickListId
);
typed_id!(
    /// One order line to pick on a pick list.
    PickLineId
);
typed_id!(
    /// A delivery run (DR-00001): one site's vehicle on one day, its stops in order.
    DeliveryRunId
);
typed_id!(
    /// An account of the finance sub-ledger (receivables control, M-Pesa, VAT output…).
    FinanceAccountId
);
typed_id!(
    /// A journal entries are posted in (Sales, Purchases, M-Pesa, Bank, a branch's cash).
    FinanceJournalId
);
typed_id!(
    /// A posted accounting entry (JE-2026-01390).
    FinanceEntryId
);
typed_id!(
    /// One debit or credit line of a posted entry.
    FinanceLineId
);
typed_id!(
    /// A match of a debit line against a credit line (a payment settling an invoice).
    FinanceMatchId
);
typed_id!(
    /// A supplier bill: the supplier's invoice matched to its receipts (BILL-2026-00054).
    SupplierBillId
);
typed_id!(
    /// A supplier payment run: bills paid together from one bank journal (PR-2026-00003).
    PaymentRunId
);
typed_id!(
    /// A file of invoices still open in the old system, checked, approved and applied once.
    OpeningImportId
);
typed_id!(
    /// One invoice brought in from the old system: the source of its entry.
    OpeningInvoiceId
);
typed_id!(
    /// A payment from a customer (RCP-2026-00891): money, a withholding certificate, or both.
    CustomerPaymentId
);
typed_id!(
    /// One M-Pesa or bank statement file imported for matching.
    StatementImportId
);
typed_id!(
    /// One line of an imported M-Pesa or bank statement.
    StatementLineId
);
typed_id!(
    /// A manual adjustment (MA-2026-00001): balanced lines posted in the Adjustments journal.
    ManualAdjustmentId
);
typed_id!(
    /// One journal export of a month (A2).
    FinanceExportId
);
typed_id!(
    /// One step in a month's close (asked, closed, sent back, re-opened).
    PeriodEventId
);
typed_id!(
    /// A sales invoice from deliveries (INV-2026-00001 once issued): the source of its entry.
    SalesInvoiceId
);
typed_id!(
    /// A customer's promise to pay an amount by a date (finance phase 8.5).
    PaymentPromiseId
);
typed_id!(
    /// An append-only note on a customer's collections.
    CollectionNoteId
);
typed_id!(
    /// A statement run: customers picked to receive their statements (finance gaps G2).
    StatementRunId
);
typed_id!(
    /// A company phone that reads the branch's "payment received" messages (finance F2).
    PaymentCheckerDeviceId
);
typed_id!(
    /// Money Medina's own account received, from the phone, Daraja, the bank or a statement.
    PaymentReceiptId
);
typed_id!(
    /// A message to the payment checker that Medina could not read.
    UnreadPaymentMessageId
);
typed_id!(
    /// A receiving-message pattern the payment checker reads with.
    PaymentMessagePatternId
);
typed_id!(
    /// A customer's confirmed money set aside for one order (finance F3).
    CustomerBalanceHoldId
);
