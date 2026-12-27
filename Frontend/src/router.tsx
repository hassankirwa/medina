//! Route tree. Public routes are the auth screens; everything under `_app`
//! passes through RequireAuth (session → Medina account → working branch).

import {
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  redirect,
} from "@tanstack/react-router";
import { CallbackPage } from "./features/auth/CallbackPage";
import { RequireAuth } from "./features/auth/RequireAuth";
import { SignInPage } from "./features/auth/SignInPage";
import {
  AuthErrorPage,
  NotSetUpPage,
  SessionExpiredPage,
  SignedOutPage,
  SuspendedPage,
} from "./features/auth/StatusPages";
import { SelectBranchPage } from "./features/me/SelectBranchPage";
import { ModulePage } from "./features/workspace/ModulePage";
import { WorkspacePage } from "./features/workspace/WorkspacePage";
import { NotFoundPage } from "./layout/NotFoundPage";
import type { Collection } from "./features/products/api";
import { isCollection } from "./features/products/labels";
import { catalogueSearch, DETAIL_TABS, type DetailTab } from "./features/products/stockLabels";
import {
  CataloguePage,
  EditDraftPage,
  ImportPage,
  ImportRunPage,
  Loading,
  MappingsPage,
  NewDraftPage,
  ProductBrowserPage,
  ProductDetailPage,
  RecordPage,
  ReviewQueuePage,
  SectionPlaceholderPage,
} from "./features/products/lazy";
import * as Procurement from "./features/procurement/lazy";
import * as ProductsLazy from "./features/products/lazy";
import { ORDER_STATUSES } from "./features/procurement/labels";
import type { OrderStatus } from "./features/procurement/api";
import type { SupplierView } from "./features/procurement/SuppliersPage";
import { isBatchView } from "./features/products/batches";
import type { BatchesSearch } from "./features/products/BatchesPage";
import type { LookupSearch } from "./features/products/LookupPage";
import { isChangeTab, type PriceListsSearch } from "./features/products/pricingLabels";
import { isCountStatus } from "./features/inventory/stockTake/labels";
import type { NewCountSearch } from "./features/inventory/stockTake/NewCountPage";
import type { StockTakeSearch } from "./features/inventory/stockTake/StockTakePage";
import { isTransferStatus } from "./features/transfers/labels";
import type { NewTransferSearch } from "./features/transfers/NewTransferPage";
import type { TransfersSearch } from "./features/transfers/TransfersPage";
import * as CustomersLazy from "./features/customers/lazy";
import { CustomersHostContext } from "./features/customers/host";
import * as FinanceLazy from "./features/finance/lazy";
import * as DriverLazy from "./features/driver/lazy";
import * as SettingsLazy from "./features/settings/lazy";
import type { JournalsSearch } from "./features/finance/JournalsPage";
import { isEntryStatus } from "./features/finance/finance";
import type { BillsSearch } from "./features/finance/payables/BillsPage";
import { isBillStatus } from "./features/finance/payables/bills";
import type { RunsSearch } from "./features/finance/payables/PaymentRunsPage";
import { isRunStatus } from "./features/finance/payables/runs";
import type { AgeingSearch } from "./features/finance/payables/SupplierAgeingPage";
import type { ReceivablesSearch } from "./features/finance/statements/AgeingPage";
import type { CollectionsSearch } from "./features/finance/credit/CollectionsPage";
import type { StatementSearch } from "./features/finance/statements/StatementPage";
import type { OpeningSearch } from "./features/finance/receipts/OpeningInvoicesPage";
import type { MatchingSearch } from "./features/finance/matching/MatchingPage";
import type { PaymentsSearch } from "./features/finance/receipts/PaymentsPage";
import { isAdjustmentStatus } from "./features/finance/close/close";
import type { InvoicesSearch } from "./features/finance/invoices/InvoicesPage";
import type { ReadySearch } from "./features/finance/invoices/ReadyToInvoicePage";
import { isCreditStatus, isInvoiceStatus } from "./features/finance/invoices/invoices";
import { isRefundStatus } from "./features/finance/refunds/api";
import type { RefundsSearch } from "./features/finance/refunds/RefundsPage";
import { isMethod, isPaymentStatus } from "./features/finance/receipts/payments";
import type { CustomersSearch } from "./features/customers/CustomersPage";
import type { CustomerImportSearch } from "./features/customers/CustomerImportPage";
import type { CreditControlSearch } from "./features/customers/CreditControlPage";
import type { LimitRequestsSearch } from "./features/customers/LimitRequestPages";
import type { BalanceUploadsSearch } from "./features/customers/BalanceUploadsPage";
import { isRequestStatus } from "./features/customers/credit";
import type { AgreementsSearch } from "./features/customers/AgreementsPage";
import { isAgreementStatus } from "./features/customers/agreements";
import * as SalesLazy from "./features/sales/lazy";
import {
  backordersSearch,
  isOrderChannel,
  ordersSearch,
  type BackordersSearch,
  type OrdersSearch,
} from "./features/sales/orders";
import * as TelesalesLazy from "./features/telesales/lazy";
import * as WarehouseLazy from "./features/warehouse/lazy";
import * as InventoryLazy from "./features/inventory/lazy";
import { isStockStatus, movementsSearch, type StockSearch } from "./features/inventory/inventory";
import {
  boardSearch,
  dispatchSearch,
  type BoardSearch,
  type DispatchSearch,
} from "./features/warehouse/warehouse";
import {
  callbacksSearch,
  historySearch,
  type CallbacksSearch,
  type HistorySearch,
} from "./features/telesales/telesales";
import * as TasksLazy from "./features/tasks/lazy";
import type { TasksSearch } from "./features/tasks/TasksPage";
import { isTaskType, isTaskView } from "./features/tasks/labels";
import {
  isCustomerStatus,
  isCustomerTab,
  isCustomerType,
  type CustomerTab,
} from "./features/customers/labels";

type RedirectSearch = { redirect?: string };
const redirectSearch = (s: Record<string, unknown>): RedirectSearch => ({
  redirect: typeof s.redirect === "string" ? s.redirect : undefined,
});

const root = createRootRoute({
  component: Outlet,
  notFoundComponent: NotFoundPage,
});

const index = createRoute({
  getParentRoute: () => root,
  path: "/",
  beforeLoad: () => {
    throw redirect({ to: "/workspace" });
  },
});

const signIn = createRoute({
  getParentRoute: () => root,
  path: "/sign-in",
  validateSearch: redirectSearch,
  component: function SignInRoute() {
    return <SignInPage redirect={signIn.useSearch().redirect} />;
  },
});

const callback = createRoute({
  getParentRoute: () => root,
  path: "/auth/callback",
  component: CallbackPage,
});
const authError = createRoute({
  getParentRoute: () => root,
  path: "/auth/error",
  component: AuthErrorPage,
});
const signedOut = createRoute({
  getParentRoute: () => root,
  path: "/signed-out",
  component: SignedOutPage,
});
const notSetUp = createRoute({
  getParentRoute: () => root,
  path: "/account/not-set-up",
  component: NotSetUpPage,
});
const suspended = createRoute({
  getParentRoute: () => root,
  path: "/account/suspended",
  component: SuspendedPage,
});

const sessionExpired = createRoute({
  getParentRoute: () => root,
  path: "/session-expired",
  validateSearch: redirectSearch,
  component: function SessionExpiredRoute() {
    return <SessionExpiredPage redirect={sessionExpired.useSearch().redirect} />;
  },
});

// The driver's page (finance F4, BD-64): a private link, no sign-in, outside the app shell.
const driverRun = createRoute({
  getParentRoute: () => root,
  path: "/driver/$token",
  component: function DriverRunRoute() {
    return (
      <Loading>
        <DriverLazy.DriverPage token={driverRun.useParams().token} />
      </Loading>
    );
  },
});

const app = createRoute({ getParentRoute: () => root, id: "_app", component: RequireAuth });

const selectBranch = createRoute({
  getParentRoute: () => app,
  path: "/select-branch",
  validateSearch: redirectSearch,
  component: function SelectBranchRoute() {
    return <SelectBranchPage redirect={selectBranch.useSearch().redirect} />;
  },
});

const workspace = createRoute({
  getParentRoute: () => app,
  path: "/workspace",
  component: WorkspacePage,
});

const moduleRoute = createRoute({
  getParentRoute: () => app,
  path: "/m/$moduleId",
  beforeLoad: ({ params }) => {
    if (params.moduleId === "products") throw redirect({ to: "/products" });
    if (params.moduleId === "customers") throw redirect({ to: "/customers" });
    // Accounts & Finance and Payments were "later" tiles until 2026-12-08; both are Finance now.
    if (["finance", "accounts", "payments"].includes(params.moduleId)) {
      throw redirect({ to: "/finance" });
    }
    // Telesales and Sales Orders were two modules until 2026-12-15; both are tabs of Sales now.
    if (params.moduleId === "sales") throw redirect({ to: "/sales" });
    if (params.moduleId === "sales-orders") throw redirect({ to: "/sales/orders" });
    if (params.moduleId === "telesales") throw redirect({ to: "/telesales" });
    // Data Import was a module of its own until 2026-11-27; it is now Products → Import.
    if (params.moduleId === "data-import") throw redirect({ to: "/products/import" });
    if (params.moduleId === "procurement") throw redirect({ to: "/procurement" });
    if (params.moduleId === "suppliers") throw redirect({ to: "/procurement/suppliers" });
    if (params.moduleId === "quality") throw redirect({ to: "/procurement/quarantine" });
    if (params.moduleId === "warehouse") throw redirect({ to: "/warehouse" });
    if (params.moduleId === "dispatch") throw redirect({ to: "/dispatch" });
    if (params.moduleId === "inventory") throw redirect({ to: "/inventory" });
    if (params.moduleId === "branch-transfers") throw redirect({ to: "/inventory/transfers" });
    if (params.moduleId === "settings") throw redirect({ to: "/settings" });
  },
  component: function ModuleRoute() {
    return <ModulePage moduleId={moduleRoute.useParams().moduleId} />;
  },
});

// Products module (F2). Filters and prefills live in the URL so a view can be
// reloaded or shared.
const products = createRoute({
  getParentRoute: () => app,
  path: "/products",
  validateSearch: catalogueSearch,
  component: function ProductsRoute() {
    return (
      <Loading>
        <ProductBrowserPage search={products.useSearch()} />
      </Loading>
    );
  },
});

const productDetail = createRoute({
  getParentRoute: () => app,
  path: "/products/p/$productId",
  validateSearch: (s: Record<string, unknown>): { tab?: DetailTab } => ({
    tab: DETAIL_TABS.find((t) => t === s.tab),
  }),
  // Stock & batches and Movements moved to Inventory (plan `inventory-module`).
  beforeLoad: ({ params, search }) => {
    if (search.tab === "stock" || search.tab === "movements") {
      throw redirect({ to: "/inventory/p/$productId", params, replace: true });
    }
  },
  component: function ProductDetailRoute() {
    const { productId } = productDetail.useParams();
    return (
      <Loading>
        <ProductDetailPage
          key={productId}
          productId={productId}
          tab={productDetail.useSearch().tab}
        />
      </Loading>
    );
  },
});

const STATUSES = ["draft", "in_review", "approved", "inactive"] as const;
const catalogue = createRoute({
  getParentRoute: () => app,
  path: "/products/catalogue",
  validateSearch: (
    s: Record<string, unknown>,
  ): { collection?: Collection; status?: (typeof STATUSES)[number] } => ({
    collection:
      typeof s.collection === "string" && isCollection(s.collection) ? s.collection : undefined,
    status: STATUSES.find((x) => x === s.status),
  }),
  component: function CatalogueRoute() {
    const { collection, status } = catalogue.useSearch();
    return (
      <Loading>
        <CataloguePage collection={collection ?? "products"} status={status} />
      </Loading>
    );
  },
});

const PREFILL_KEYS = ["product_id", "sku_id", "owner_type", "owner_id"] as const;
type Prefill = Partial<Record<(typeof PREFILL_KEYS)[number], string>>;
const newDraft = createRoute({
  getParentRoute: () => app,
  path: "/products/catalogue/$collection/new",
  validateSearch: (s: Record<string, unknown>): Prefill =>
    Object.fromEntries(
      PREFILL_KEYS.filter((k) => typeof s[k] === "string").map((k) => [k, s[k] as string]),
    ),
  component: function NewDraftRoute() {
    const { collection } = newDraft.useParams();
    const prefill = newDraft.useSearch();
    if (!isCollection(collection)) return <NotFoundPage />;
    return (
      <Loading>
        <NewDraftPage key={collection} collection={collection} prefill={prefill} />
      </Loading>
    );
  },
});

const record = createRoute({
  getParentRoute: () => app,
  path: "/products/catalogue/$collection/$recordId",
  component: function RecordRoute() {
    const { collection, recordId } = record.useParams();
    if (!isCollection(collection)) return <NotFoundPage />;
    return (
      <Loading>
        <RecordPage key={recordId} collection={collection} recordId={recordId} />
      </Loading>
    );
  },
});

const editDraft = createRoute({
  getParentRoute: () => app,
  path: "/products/catalogue/$collection/$recordId/edit",
  component: function EditDraftRoute() {
    const { collection, recordId } = editDraft.useParams();
    if (!isCollection(collection)) return <NotFoundPage />;
    return (
      <Loading>
        <EditDraftPage key={recordId} collection={collection} recordId={recordId} />
      </Loading>
    );
  },
});

const reviewQueue = createRoute({
  getParentRoute: () => app,
  path: "/products/review",
  component: function ReviewQueueRoute() {
    return (
      <Loading>
        <ReviewQueuePage />
      </Loading>
    );
  },
});

// Catalogue import lives in Products (it only imports the catalogue today).
const importHome = createRoute({
  getParentRoute: () => app,
  path: "/products/import",
  component: function ImportRoute() {
    return (
      <Loading>
        <ImportPage />
      </Loading>
    );
  },
});

const importMappings = createRoute({
  getParentRoute: () => app,
  path: "/products/import/mappings",
  validateSearch: (s: Record<string, unknown>): { wording?: string } => ({
    wording: typeof s.wording === "string" && s.wording !== "" ? s.wording : undefined,
  }),
  component: function MappingsRoute() {
    return (
      <Loading>
        <MappingsPage wording={importMappings.useSearch().wording} />
      </Loading>
    );
  },
});

const importRun = createRoute({
  getParentRoute: () => app,
  path: "/products/import/$runId",
  validateSearch: (s: Record<string, unknown>): { existing?: boolean; reason?: string } => ({
    existing: s.existing === true || s.existing === "true" ? true : undefined,
    reason: typeof s.reason === "string" && s.reason !== "" ? s.reason : undefined,
  }),
  component: function ImportRunRoute() {
    const { runId } = importRun.useParams();
    const { existing, reason } = importRun.useSearch();
    return (
      <Loading>
        <ImportRunPage key={runId} runId={runId} existing={existing} reason={reason} />
      </Loading>
    );
  },
});

// Products sections that wait for later modules (placeholders, phase 1).
const placeholderRoute = (path: string, section: "prices" | "categories") =>
  createRoute({
    getParentRoute: () => app,
    path,
    component: function PlaceholderRoute() {
      return (
        <Loading>
          <SectionPlaceholderPage section={section} />
        </Loading>
      );
    },
  });
const categoriesAndUnits = placeholderRoute("/products/categories", "categories");

// Stock adjustment (StockAdjust design): branch and pack in the URL.
const stockAdjust = createRoute({
  getParentRoute: () => app,
  path: "/inventory/p/$productId/adjust",
  validateSearch: (s: Record<string, unknown>): { branch?: string; sku?: string } => ({
    branch: typeof s.branch === "string" && s.branch !== "" ? s.branch : undefined,
    sku: typeof s.sku === "string" && s.sku !== "" ? s.sku : undefined,
  }),
  component: function StockAdjustRoute() {
    const { productId } = stockAdjust.useParams();
    const { branch, sku } = stockAdjust.useSearch();
    return (
      <Loading>
        <ProductsLazy.StockAdjustPage
          key={productId}
          productId={productId}
          branch={branch}
          sku={sku}
        />
      </Loading>
    );
  },
});

const adjustments = createRoute({
  getParentRoute: () => app,
  path: "/inventory/adjustments",
  validateSearch: (s: Record<string, unknown>): { branch?: string } => ({
    branch: typeof s.branch === "string" && s.branch !== "" ? s.branch : undefined,
  }),
  component: function AdjustmentsRoute() {
    const { branch } = adjustments.useSearch();
    return (
      <Loading>
        <ProductsLazy.AdjustmentsPage key={branch ?? ""} branch={branch} />
      </Loading>
    );
  },
});

// Procurement module (F6): purchase orders, goods receipts, suppliers and the
// quarantine queue. Filters live in the URL.
const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : undefined);

const orders = createRoute({
  getParentRoute: () => app,
  path: "/procurement",
  validateSearch: (
    s: Record<string, unknown>,
  ): { q?: string; status?: OrderStatus; supplier?: string } => ({
    q: str(s.q),
    status: ORDER_STATUSES.find((x) => x === s.status),
    supplier: str(s.supplier),
  }),
  component: function OrdersRoute() {
    const { q, status, supplier } = orders.useSearch();
    return (
      <Loading>
        <Procurement.OrdersPage q={q} status={status} supplier={supplier} />
      </Loading>
    );
  },
});

const newOrder = createRoute({
  getParentRoute: () => app,
  path: "/procurement/orders/new",
  component: function NewOrderRoute() {
    return (
      <Loading>
        <Procurement.NewOrderPage />
      </Loading>
    );
  },
});

const order = createRoute({
  getParentRoute: () => app,
  path: "/procurement/orders/$orderId",
  // `emailed`: the addresses the order was just emailed to, for the notice.
  validateSearch: (s: Record<string, unknown>): { emailed?: string } =>
    typeof s.emailed === "string" && s.emailed ? { emailed: s.emailed } : {},
  component: function OrderRoute() {
    const { orderId } = order.useParams();
    const { emailed } = order.useSearch();
    return (
      <Loading>
        <Procurement.OrderPage key={orderId} orderId={orderId} emailed={emailed} />
      </Loading>
    );
  },
});

const editOrder = createRoute({
  getParentRoute: () => app,
  path: "/procurement/orders/$orderId/edit",
  component: function EditOrderRoute() {
    const { orderId } = editOrder.useParams();
    return (
      <Loading>
        <Procurement.EditOrderPage key={orderId} orderId={orderId} />
      </Loading>
    );
  },
});

const orderDocument = createRoute({
  getParentRoute: () => app,
  path: "/procurement/orders/$orderId/document",
  component: function OrderDocumentRoute() {
    const { orderId } = orderDocument.useParams();
    return (
      <Loading>
        <Procurement.OrderDocumentPage key={orderId} orderId={orderId} />
      </Loading>
    );
  },
});

const orderEmail = createRoute({
  getParentRoute: () => app,
  path: "/procurement/orders/$orderId/email",
  component: function OrderEmailRoute() {
    const { orderId } = orderEmail.useParams();
    return (
      <Loading>
        <Procurement.OrderEmailPage key={orderId} orderId={orderId} />
      </Loading>
    );
  },
});

const RECEIPT_STATUSES = ["draft", "posted"] as const;
const receipts = createRoute({
  getParentRoute: () => app,
  path: "/procurement/receipts",
  validateSearch: (s: Record<string, unknown>): { status?: (typeof RECEIPT_STATUSES)[number] } => ({
    status: RECEIPT_STATUSES.find((x) => x === s.status),
  }),
  component: function ReceiptsRoute() {
    return (
      <Loading>
        <Procurement.ReceiptsPage status={receipts.useSearch().status} />
      </Loading>
    );
  },
});

const newReceipt = createRoute({
  getParentRoute: () => app,
  path: "/procurement/receipts/new",
  validateSearch: (s: Record<string, unknown>): { order?: string } => ({ order: str(s.order) }),
  component: function NewReceiptRoute() {
    const { order: orderId } = newReceipt.useSearch();
    return (
      <Loading>
        <Procurement.NewReceiptPage key={orderId} orderId={orderId} />
      </Loading>
    );
  },
});

const receipt = createRoute({
  getParentRoute: () => app,
  path: "/procurement/receipts/$receiptId",
  component: function ReceiptRoute() {
    const { receiptId } = receipt.useParams();
    return (
      <Loading>
        <Procurement.ReceiptPage key={receiptId} receiptId={receiptId} />
      </Loading>
    );
  },
});

const editReceipt = createRoute({
  getParentRoute: () => app,
  path: "/procurement/receipts/$receiptId/edit",
  component: function EditReceiptRoute() {
    const { receiptId } = editReceipt.useParams();
    return (
      <Loading>
        <Procurement.EditReceiptPage key={receiptId} receiptId={receiptId} />
      </Loading>
    );
  },
});

const SUPPLIER_VIEWS: SupplierView[] = ["active", "blocked", "inactive"];
const suppliers = createRoute({
  getParentRoute: () => app,
  path: "/procurement/suppliers",
  validateSearch: (s: Record<string, unknown>): { q?: string; view?: SupplierView } => ({
    q: str(s.q),
    view: SUPPLIER_VIEWS.find((x) => x === s.view),
  }),
  component: function SuppliersRoute() {
    const { q, view } = suppliers.useSearch();
    return (
      <Loading>
        <Procurement.SuppliersPage q={q} view={view} />
      </Loading>
    );
  },
});

const supplier = createRoute({
  getParentRoute: () => app,
  path: "/procurement/suppliers/$supplierId",
  component: function SupplierRoute() {
    const { supplierId } = supplier.useParams();
    return (
      <Loading>
        <Procurement.SupplierDetailPage key={supplierId} supplierId={supplierId} />
      </Loading>
    );
  },
});

const quarantine = createRoute({
  getParentRoute: () => app,
  path: "/procurement/quarantine",
  component: function QuarantineRoute() {
    return (
      <Loading>
        <Procurement.QuarantinePage />
      </Loading>
    );
  },
});

// New / edit product on one page (NewProduct design, screen 4).
const newProduct = createRoute({
  getParentRoute: () => app,
  path: "/products/new",
  component: function NewProductRoute() {
    return (
      <Loading>
        <ProductsLazy.NewProductPage />
      </Loading>
    );
  },
});

const editProduct = createRoute({
  getParentRoute: () => app,
  path: "/products/p/$productId/edit",
  validateSearch: (s: Record<string, unknown>): { saved?: boolean } => ({
    saved: s.saved === true || s.saved === "true" ? true : undefined,
  }),
  component: function EditProductRoute() {
    const { productId } = editProduct.useParams();
    const { saved } = editProduct.useSearch();
    return (
      <Loading>
        <ProductsLazy.EditProductPage key={productId} productId={productId} savedNotice={saved} />
      </Loading>
    );
  },
});

// Products → Batches & expiry (design 3) and the mobile lookup (design 7).
const batchesRoute = createRoute({
  getParentRoute: () => app,
  path: "/inventory/batches",
  validateSearch: (s: Record<string, unknown>): BatchesSearch => ({
    view: isBatchView(s.view) && s.view !== "short" ? s.view : undefined,
    branch: str(s.branch),
    product: str(s.product),
  }),
  component: function BatchesRoute() {
    return (
      <Loading>
        <ProductsLazy.BatchesPage {...batchesRoute.useSearch()} />
      </Loading>
    );
  },
});

const lookupRoute = createRoute({
  getParentRoute: () => app,
  path: "/inventory/lookup",
  validateSearch: (s: Record<string, unknown>): LookupSearch => ({
    q: str(s.q),
    product: str(s.product),
  }),
  component: function LookupRoute() {
    const { q, product } = lookupRoute.useSearch();
    return (
      <Loading>
        <ProductsLazy.LookupPage q={q} product={product} />
      </Loading>
    );
  },
});

// Pricing (phase 2): price lists, price change requests (design 5) and the
// governed pricing setting. Status tab and search live in the URL.
const priceLists = createRoute({
  getParentRoute: () => app,
  path: "/products/price-lists",
  validateSearch: (s: Record<string, unknown>): PriceListsSearch => ({
    status: isChangeTab(s.status) && s.status !== "submitted" ? s.status : undefined,
    branch: str(s.branch),
    level: s.level === "retail" ? "retail" : undefined,
    own: s.own === true || s.own === "true" ? true : undefined,
    below: s.below === true || s.below === "true" ? true : undefined,
    flagged: s.flagged === true || s.flagged === "true" ? true : undefined,
  }),
  component: function PriceListsRoute() {
    return (
      <Loading>
        <ProductsLazy.PriceListsPage {...priceLists.useSearch()} />
      </Loading>
    );
  },
});

const pricingSettings = createRoute({
  getParentRoute: () => app,
  path: "/products/price-lists/settings",
  component: function PricingSettingsRoute() {
    return (
      <Loading>
        <ProductsLazy.PricingSettingsPage />
      </Loading>
    );
  },
});

// Price list import and export (design B2): the list to export first in the URL.
const priceImport = createRoute({
  getParentRoute: () => app,
  path: "/products/price-lists/import",
  validateSearch: (s: Record<string, unknown>): { branch?: string } => ({ branch: str(s.branch) }),
  component: function PriceImportRoute() {
    return (
      <Loading>
        <ProductsLazy.PriceImportPage {...priceImport.useSearch()} />
      </Loading>
    );
  },
});

const newPriceChange = createRoute({
  getParentRoute: () => app,
  path: "/products/p/$productId/price-change/new",
  validateSearch: (s: Record<string, unknown>): { sku?: string; branch?: string } => ({
    sku: str(s.sku),
    branch: str(s.branch),
  }),
  component: function NewPriceChangeRoute() {
    const { productId } = newPriceChange.useParams();
    const { sku, branch } = newPriceChange.useSearch();
    return (
      <Loading>
        <ProductsLazy.NewPriceChangePage
          key={productId}
          productId={productId}
          sku={sku}
          branch={branch}
        />
      </Loading>
    );
  },
});

const priceChange = createRoute({
  getParentRoute: () => app,
  path: "/products/price-changes/$priceChangeId",
  component: function PriceChangeRoute() {
    const { priceChangeId } = priceChange.useParams();
    return (
      <Loading>
        <ProductsLazy.PriceChangeDetailPage key={priceChangeId} id={priceChangeId} />
      </Loading>
    );
  },
});

// Stock transfers (phase 3, design D): filters in the URL; a new transfer can start
// from a product with its SKU and quantity.
const transfers = createRoute({
  getParentRoute: () => app,
  path: "/inventory/transfers",
  validateSearch: (s: Record<string, unknown>): TransfersSearch => ({
    status: isTransferStatus(s.status) ? s.status : undefined,
    branch: str(s.branch),
    short: s.short === true || s.short === "true" ? true : undefined,
  }),
  component: function TransfersRoute() {
    return (
      <Loading>
        <ProductsLazy.TransfersPage {...transfers.useSearch()} />
      </Loading>
    );
  },
});

const newTransfer = createRoute({
  getParentRoute: () => app,
  path: "/inventory/transfers/new",
  validateSearch: (s: Record<string, unknown>): NewTransferSearch => {
    const qty = Number(s.qty);
    return {
      branch: str(s.branch),
      sku: str(s.sku),
      qty: Number.isInteger(qty) && qty > 0 ? qty : undefined,
    };
  },
  component: function NewTransferRoute() {
    const search = newTransfer.useSearch();
    return (
      <Loading>
        <ProductsLazy.NewTransferPage
          key={`${search.sku ?? ""}:${search.branch ?? ""}`}
          {...search}
        />
      </Loading>
    );
  },
});

const transfer = createRoute({
  getParentRoute: () => app,
  path: "/inventory/transfers/$transferId",
  component: function TransferRoute() {
    const { transferId } = transfer.useParams();
    return (
      <Loading>
        <ProductsLazy.TransferPage key={transferId} id={transferId} />
      </Loading>
    );
  },
});

// Inventory module (plan `inventory-module`): how much we hold and where. Overview, stock on
// hand, a product's stock and the movements feed; filters live in the URL.
const inventoryHome = createRoute({
  getParentRoute: () => app,
  path: "/inventory",
  validateSearch: (s: Record<string, unknown>): { branch?: string } => ({ branch: str(s.branch) }),
  component: function InventoryRoute() {
    return (
      <Loading>
        <InventoryLazy.OverviewPage branch={inventoryHome.useSearch().branch} />
      </Loading>
    );
  },
});

const inventoryStock = createRoute({
  getParentRoute: () => app,
  path: "/inventory/stock",
  validateSearch: (s: Record<string, unknown>): StockSearch => ({
    status: isStockStatus(s.status) ? s.status : undefined,
    branch: str(s.branch),
    category: str(s.category),
    q: str(s.q),
  }),
  component: function InventoryStockRoute() {
    return (
      <Loading>
        <InventoryLazy.StockPage {...inventoryStock.useSearch()} />
      </Loading>
    );
  },
});

const inventoryMovements = createRoute({
  getParentRoute: () => app,
  path: "/inventory/movements",
  validateSearch: movementsSearch,
  component: function InventoryMovementsRoute() {
    return (
      <Loading>
        <InventoryLazy.MovementsPage {...inventoryMovements.useSearch()} />
      </Loading>
    );
  },
});

const inventoryProduct = createRoute({
  getParentRoute: () => app,
  path: "/inventory/p/$productId",
  component: function InventoryProductRoute() {
    const { productId } = inventoryProduct.useParams();
    return (
      <Loading>
        <InventoryLazy.ProductStockPage key={productId} productId={productId} />
      </Loading>
    );
  },
});

// Stock take (plan `stock-take`): counts with status and branch filters in the URL; a new
// count can start from a product; one count is counted, reviewed or read as a report.
const stockTake = createRoute({
  getParentRoute: () => app,
  path: "/inventory/stock-take",
  validateSearch: (s: Record<string, unknown>): StockTakeSearch => ({
    status: isCountStatus(s.status) ? s.status : undefined,
    site: str(s.site),
  }),
  component: function StockTakeRoute() {
    return (
      <Loading>
        <InventoryLazy.StockTakePage {...stockTake.useSearch()} />
      </Loading>
    );
  },
});

const newCount = createRoute({
  getParentRoute: () => app,
  path: "/inventory/stock-take/new",
  validateSearch: (s: Record<string, unknown>): NewCountSearch => ({
    site: str(s.site),
    product: str(s.product),
  }),
  component: function NewCountRoute() {
    const search = newCount.useSearch();
    return (
      <Loading>
        <InventoryLazy.NewCountPage key={search.product ?? ""} {...search} />
      </Loading>
    );
  },
});

const stockCount = createRoute({
  getParentRoute: () => app,
  path: "/inventory/stock-take/$countId",
  component: function StockCountRoute() {
    const { countId } = stockCount.useParams();
    return (
      <Loading>
        <InventoryLazy.CountPage key={countId} id={countId} />
      </Loading>
    );
  },
});

// Stock screens lived under Products until 2026-12-15: old links, bookmarks and task links
// land on their new home with the same parameters and filters.
const movedFromProducts = (from: string, to: string) =>
  createRoute({
    getParentRoute: () => app,
    path: from,
    validateSearch: (s: Record<string, unknown>) => s,
    beforeLoad: ({ params, search }) => {
      throw redirect({
        to: to as "/inventory",
        params: params as never,
        search: search as never,
        replace: true,
      });
    },
  });
const MOVED = [
  ["/products/batches", "/inventory/batches"],
  ["/products/lookup", "/inventory/lookup"],
  ["/products/adjustments", "/inventory/adjustments"],
  ["/products/transfers", "/inventory/transfers"],
  ["/products/transfers/new", "/inventory/transfers/new"],
  ["/products/transfers/$transferId", "/inventory/transfers/$transferId"],
  ["/products/stock-take", "/inventory/stock-take"],
  ["/products/p/$productId/adjust", "/inventory/p/$productId/adjust"],
].map(([from, to]) => movedFromProducts(from!, to!));

// Customers module (sales slice 1, designs S1–S3): filters in the URL; the detail's tab too.
const customersSearch = (s: Record<string, unknown>): CustomersSearch => ({
  q: str(s.q),
  branch: str(s.branch),
  type: isCustomerType(s.type) ? s.type : undefined,
  route: str(s.route),
  status: isCustomerStatus(s.status) ? s.status : undefined,
  over: s.over === true || s.over === "true" ? true : undefined,
});
const customers = createRoute({
  getParentRoute: () => app,
  path: "/customers",
  validateSearch: customersSearch,
  component: function CustomersRoute() {
    return (
      <Loading>
        <CustomersLazy.CustomersPage {...customers.useSearch()} />
      </Loading>
    );
  },
});

const newCustomer = createRoute({
  getParentRoute: () => app,
  path: "/customers/new",
  component: function NewCustomerRoute() {
    return (
      <Loading>
        <CustomersLazy.NewCustomerPage />
      </Loading>
    );
  },
});

const customerImport = createRoute({
  getParentRoute: () => app,
  path: "/customers/import",
  validateSearch: (s: Record<string, unknown>): CustomerImportSearch => ({ run: str(s.run) }),
  component: function CustomerImportRoute() {
    return (
      <Loading>
        <CustomersLazy.CustomerImportPage {...customerImport.useSearch()} />
      </Loading>
    );
  },
});

// Credit control (sales slice 1 phase 2, designs CR1, S4b): finance and the director.
const creditControl = createRoute({
  getParentRoute: () => app,
  path: "/customers/credit",
  validateSearch: (s: Record<string, unknown>): CreditControlSearch => ({
    branch: str(s.branch),
    status: isCustomerStatus(s.status) ? s.status : undefined,
    over: s.over === true || s.over === "true" ? true : undefined,
    overdue: s.overdue === true || s.overdue === "true" ? true : undefined,
  }),
  component: function CreditControlRoute() {
    return (
      <Loading>
        <CustomersLazy.CreditControlPage {...creditControl.useSearch()} />
      </Loading>
    );
  },
});

const limitRequests = createRoute({
  getParentRoute: () => app,
  path: "/customers/credit/requests",
  validateSearch: (s: Record<string, unknown>): LimitRequestsSearch => ({
    status: isRequestStatus(s.status) && s.status !== "submitted" ? s.status : undefined,
  }),
  component: function LimitRequestsRoute() {
    return (
      <Loading>
        <CustomersLazy.LimitRequestsPage {...limitRequests.useSearch()} />
      </Loading>
    );
  },
});

const limitRequest = createRoute({
  getParentRoute: () => app,
  path: "/customers/credit/requests/$requestId",
  component: function LimitRequestRoute() {
    const { requestId } = limitRequest.useParams();
    return (
      <Loading>
        <CustomersLazy.LimitRequestPage key={requestId} id={requestId} />
      </Loading>
    );
  },
});

const balanceUploads = createRoute({
  getParentRoute: () => app,
  path: "/customers/credit/uploads",
  validateSearch: (s: Record<string, unknown>): BalanceUploadsSearch => ({ run: str(s.run) }),
  component: function BalanceUploadsRoute() {
    return (
      <Loading>
        <CustomersLazy.BalanceUploadsPage {...balanceUploads.useSearch()} />
      </Loading>
    );
  },
});

// Price agreements (sales slice 1 phase 3, designs S5a, S5b, BD-52).
const agreements = createRoute({
  getParentRoute: () => app,
  path: "/customers/agreements",
  validateSearch: (s: Record<string, unknown>): AgreementsSearch => ({
    q: str(s.q),
    status: isAgreementStatus(s.status) ? s.status : undefined,
    branch: str(s.branch),
    ending: s.ending === true || s.ending === "true" ? true : undefined,
  }),
  component: function AgreementsRoute() {
    return (
      <Loading>
        <CustomersLazy.AgreementsPage {...agreements.useSearch()} />
      </Loading>
    );
  },
});

const newAgreement = createRoute({
  getParentRoute: () => app,
  path: "/customers/agreements/new",
  validateSearch: (s: Record<string, unknown>): { customer?: string } => ({
    customer: str(s.customer),
  }),
  component: function NewAgreementRoute() {
    const { customer } = newAgreement.useSearch();
    return (
      <Loading>
        <CustomersLazy.NewAgreementPage key={customer ?? ""} customer={customer} />
      </Loading>
    );
  },
});

const agreement = createRoute({
  getParentRoute: () => app,
  path: "/customers/agreements/$agreementId",
  component: function AgreementRoute() {
    const { agreementId } = agreement.useParams();
    return (
      <Loading>
        <CustomersLazy.AgreementPage key={agreementId} id={agreementId} />
      </Loading>
    );
  },
});

const amendAgreement = createRoute({
  getParentRoute: () => app,
  path: "/customers/agreements/$agreementId/amend",
  component: function AmendAgreementRoute() {
    const { agreementId } = amendAgreement.useParams();
    return (
      <Loading>
        <CustomersLazy.AmendAgreementPage key={agreementId} id={agreementId} />
      </Loading>
    );
  },
});

// The Sales module's Customers tab (plan `sales-module-unified`): the same list and detail as
// the Customers module, in the Sales frame.
const salesCustomers = createRoute({
  getParentRoute: () => app,
  path: "/sales/customers",
  validateSearch: customersSearch,
  component: function SalesCustomersRoute() {
    return (
      <CustomersHostContext.Provider value="sales">
        <Loading>
          <CustomersLazy.CustomersPage {...salesCustomers.useSearch()} />
        </Loading>
      </CustomersHostContext.Provider>
    );
  },
});
const salesCustomer = createRoute({
  getParentRoute: () => app,
  path: "/sales/customers/$customerId",
  validateSearch: (s: Record<string, unknown>): { tab?: CustomerTab } => ({
    tab: isCustomerTab(s.tab) && s.tab !== "overview" ? s.tab : undefined,
  }),
  component: function SalesCustomerRoute() {
    const { customerId } = salesCustomer.useParams();
    const { tab } = salesCustomer.useSearch();
    return (
      <CustomersHostContext.Provider value="sales">
        <Loading>
          <CustomersLazy.CustomerPage key={customerId} id={customerId} tab={tab} />
        </Loading>
      </CustomersHostContext.Provider>
    );
  },
});

const customer = createRoute({
  getParentRoute: () => app,
  path: "/customers/$customerId",
  validateSearch: (s: Record<string, unknown>): { tab?: CustomerTab } => ({
    tab: isCustomerTab(s.tab) && s.tab !== "overview" ? s.tab : undefined,
  }),
  component: function CustomerRoute() {
    const { customerId } = customer.useParams();
    const { tab } = customer.useSearch();
    return (
      <Loading>
        <CustomersLazy.CustomerPage key={customerId} id={customerId} tab={tab} />
      </Loading>
    );
  },
});

const editCustomer = createRoute({
  getParentRoute: () => app,
  path: "/customers/$customerId/edit",
  component: function EditCustomerRoute() {
    const { customerId } = editCustomer.useParams();
    return (
      <Loading>
        <CustomersLazy.EditCustomerPage key={customerId} id={customerId} />
      </Loading>
    );
  },
});

// The Sales tile lands here: the call desk for an agent, the orders for everyone else.
const salesHome = createRoute({
  getParentRoute: () => app,
  path: "/sales",
  component: function SalesHomeRoute() {
    return (
      <Loading>
        <SalesLazy.SalesHome />
      </Loading>
    );
  },
});

// Sales orders (sales slice 2 phase 3, designs O1–O6): filters in the URL; a new order can
// start from a customer or as a walk-in sale.
const salesOrders = createRoute({
  getParentRoute: () => app,
  path: "/sales/orders",
  validateSearch: (s: Record<string, unknown>): OrdersSearch => ordersSearch(s),
  component: function SalesOrdersRoute() {
    return (
      <Loading>
        <SalesLazy.OrdersPage {...salesOrders.useSearch()} />
      </Loading>
    );
  },
});
const newSalesOrder = createRoute({
  getParentRoute: () => app,
  path: "/sales/orders/new",
  validateSearch: (
    s: Record<string, unknown>,
  ): { channel?: OrdersSearch["channel"]; customer?: string; call?: string } => ({
    channel: isOrderChannel(s.channel) ? s.channel : undefined,
    customer: str(s.customer),
    call: str(s.call),
  }),
  component: function NewSalesOrderRoute() {
    const search = newSalesOrder.useSearch();
    return (
      <Loading>
        <SalesLazy.NewOrderPage
          key={`${search.channel ?? ""}:${search.customer ?? ""}`}
          {...search}
        />
      </Loading>
    );
  },
});
const salesOrder = createRoute({
  getParentRoute: () => app,
  path: "/sales/orders/$orderId",
  // `cancel` / `delivery`: opened from the Sales orders ⋯ menu's "Cancel order" or "Edit
  // delivery address", that dialog up.
  validateSearch: (s: Record<string, unknown>): { cancel?: boolean; delivery?: boolean } => ({
    cancel: s.cancel === true || s.cancel === "true" ? true : undefined,
    delivery: s.delivery === true || s.delivery === "true" ? true : undefined,
  }),
  component: function SalesOrderRoute() {
    const { orderId } = salesOrder.useParams();
    const { cancel, delivery } = salesOrder.useSearch();
    return (
      <Loading>
        <SalesLazy.OrderPage key={orderId} id={orderId} cancel={cancel} delivery={delivery} />
      </Loading>
    );
  },
});
// A balance hold waiting for confirmation (finance F3), opened from My Tasks.
const balanceHold = createRoute({
  getParentRoute: () => app,
  path: "/sales/balance-holds/$holdId",
  component: function BalanceHoldRoute() {
    const { holdId } = balanceHold.useParams();
    return (
      <Loading>
        <SalesLazy.BalanceHoldPage key={holdId} holdId={holdId} />
      </Loading>
    );
  },
});
const editSalesOrder = createRoute({
  getParentRoute: () => app,
  path: "/sales/orders/$orderId/edit",
  // `call`: the call the order is taken in (its bar stays on top).
  validateSearch: (s: Record<string, unknown>): { call?: string } => ({ call: str(s.call) }),
  component: function EditSalesOrderRoute() {
    const { orderId } = editSalesOrder.useParams();
    const { call } = editSalesOrder.useSearch();
    return (
      <Loading>
        <SalesLazy.EditOrderPage key={orderId} id={orderId} call={call} />
      </Loading>
    );
  },
});
const reviewSalesOrder = createRoute({
  getParentRoute: () => app,
  path: "/sales/orders/$orderId/review",
  component: function ReviewSalesOrderRoute() {
    const { orderId } = reviewSalesOrder.useParams();
    return (
      <Loading>
        <SalesLazy.ReviewPage key={orderId} id={orderId} />
      </Loading>
    );
  },
});
const salesOrderApproval = createRoute({
  getParentRoute: () => app,
  path: "/sales/orders/$orderId/approval",
  component: function SalesOrderApprovalRoute() {
    const { orderId } = salesOrderApproval.useParams();
    return (
      <Loading>
        <SalesLazy.ApprovalPage key={orderId} id={orderId} />
      </Loading>
    );
  },
});
const printSalesOrder = createRoute({
  getParentRoute: () => app,
  path: "/sales/orders/$orderId/print",
  component: function PrintSalesOrderRoute() {
    const { orderId } = printSalesOrder.useParams();
    return (
      <Loading>
        <SalesLazy.PrintPage key={orderId} id={orderId} />
      </Loading>
    );
  },
});
const salesBackorders = createRoute({
  getParentRoute: () => app,
  path: "/sales/backorders",
  validateSearch: (s: Record<string, unknown>): BackordersSearch => backordersSearch(s),
  component: function SalesBackordersRoute() {
    return (
      <Loading>
        <SalesLazy.BackordersPage {...salesBackorders.useSearch()} />
      </Loading>
    );
  },
});

// Warehouse and Dispatch (sales slice 3 phase 3, designs W1–W3, D1–D4): the board, pick lists,
// the packing check, the delivery note, the Ready list and delivery runs; filters in the URL.
const warehouseBoard = createRoute({
  getParentRoute: () => app,
  path: "/warehouse",
  validateSearch: (s: Record<string, unknown>): BoardSearch => boardSearch(s),
  component: function WarehouseBoardRoute() {
    return (
      <Loading>
        <WarehouseLazy.BoardPage {...warehouseBoard.useSearch()} />
      </Loading>
    );
  },
});
// Warehouse plan Phase 3: scan and do, and the product gaps report.
const warehouseScan = createRoute({
  getParentRoute: () => app,
  path: "/warehouse/scan",
  component: function WarehouseScanRoute() {
    return (
      <Loading>
        <WarehouseLazy.ScanPage />
      </Loading>
    );
  },
});
// Warehouse plan Phase 5: put-away, refill tasks and pick bin minimum and maximum.
const warehousePutAway = createRoute({
  getParentRoute: () => app,
  path: "/warehouse/put-away",
  component: function WarehousePutAwayRoute() {
    return (
      <Loading>
        <WarehouseLazy.PutAwayPage />
      </Loading>
    );
  },
});
const warehouseTasks = createRoute({
  getParentRoute: () => app,
  path: "/warehouse/tasks",
  component: function WarehouseTasksRoute() {
    return (
      <Loading>
        <WarehouseLazy.WarehouseTasksPage />
      </Loading>
    );
  },
});
const warehouseTask = createRoute({
  getParentRoute: () => app,
  path: "/warehouse/tasks/$taskId",
  component: function WarehouseTaskRoute() {
    const { taskId } = warehouseTask.useParams();
    return (
      <Loading>
        <WarehouseLazy.WarehouseTaskPage key={taskId} id={taskId} />
      </Loading>
    );
  },
});
const pickBins = createRoute({
  getParentRoute: () => app,
  path: "/warehouse/pick-bins",
  component: function PickBinsRoute() {
    return (
      <Loading>
        <WarehouseLazy.PickBinsPage />
      </Loading>
    );
  },
});
const productGaps = createRoute({
  getParentRoute: () => app,
  path: "/warehouse/product-gaps",
  validateSearch: (s: Record<string, unknown>): { missing?: string } =>
    typeof s.missing === "string" && s.missing ? { missing: s.missing } : {},
  component: function ProductGapsRoute() {
    const { missing } = productGaps.useSearch();
    const navigate = productGaps.useNavigate();
    return (
      <Loading>
        <WarehouseLazy.ProductGapsPage
          missing={missing ?? null}
          onMissing={(m) => void navigate({ search: m ? { missing: m } : {}, replace: true })}
        />
      </Loading>
    );
  },
});
const pickList = createRoute({
  getParentRoute: () => app,
  path: "/warehouse/pick-lists/$listId",
  component: function PickListRoute() {
    const { listId } = pickList.useParams();
    return (
      <Loading>
        <WarehouseLazy.PickListPage key={listId} id={listId} />
      </Loading>
    );
  },
});
const packOrder = createRoute({
  getParentRoute: () => app,
  path: "/warehouse/orders/$orderId/pack",
  component: function PackOrderRoute() {
    const { orderId } = packOrder.useParams();
    return (
      <Loading>
        <WarehouseLazy.PackPage key={orderId} id={orderId} />
      </Loading>
    );
  },
});
const deliveryNote = createRoute({
  getParentRoute: () => app,
  path: "/warehouse/orders/$orderId/delivery-note",
  component: function DeliveryNoteRoute() {
    const { orderId } = deliveryNote.useParams();
    return (
      <Loading>
        <WarehouseLazy.DeliveryNotePage key={orderId} id={orderId} />
      </Loading>
    );
  },
});
const dispatchReady = createRoute({
  getParentRoute: () => app,
  path: "/dispatch",
  validateSearch: (s: Record<string, unknown>): DispatchSearch => dispatchSearch(s),
  component: function DispatchReadyRoute() {
    return (
      <Loading>
        <WarehouseLazy.ReadyPage {...dispatchReady.useSearch()} />
      </Loading>
    );
  },
});
const deliveryRuns = createRoute({
  getParentRoute: () => app,
  path: "/dispatch/runs",
  validateSearch: (s: Record<string, unknown>): DispatchSearch => dispatchSearch(s),
  component: function DeliveryRunsRoute() {
    return (
      <Loading>
        <WarehouseLazy.RunsPage {...deliveryRuns.useSearch()} />
      </Loading>
    );
  },
});
const deliveryRun = createRoute({
  getParentRoute: () => app,
  path: "/dispatch/runs/$runId",
  component: function DeliveryRunRoute() {
    const { runId } = deliveryRun.useParams();
    return (
      <Loading>
        <WarehouseLazy.RunPage key={runId} id={runId} />
      </Loading>
    );
  },
});

// Telesales (sales slice 2 phase 4, designs T1–T4): the call desk, a call in progress, the
// callbacks list and the call history, filters in the URL.
const telesalesDesk = createRoute({
  getParentRoute: () => app,
  path: "/telesales",
  // `customer` (and `order`): "Call customer" on an order opens the desk ready to call them.
  validateSearch: (s: Record<string, unknown>): { customer?: string; order?: string } => ({
    customer: str(s.customer),
    order: str(s.order),
  }),
  component: function TelesalesDeskRoute() {
    const { customer, order } = telesalesDesk.useSearch();
    return (
      <Loading>
        <TelesalesLazy.CallDeskPage
          key={`${customer ?? ""}:${order ?? ""}`}
          customer={customer}
          order={order}
        />
      </Loading>
    );
  },
});
const telesalesCall = createRoute({
  getParentRoute: () => app,
  path: "/telesales/calls/$callId",
  component: function TelesalesCallRoute() {
    const { callId } = telesalesCall.useParams();
    return (
      <Loading>
        <TelesalesLazy.ActiveCallPage key={callId} id={callId} />
      </Loading>
    );
  },
});
const telesalesCallbacks = createRoute({
  getParentRoute: () => app,
  path: "/telesales/callbacks",
  validateSearch: (s: Record<string, unknown>): CallbacksSearch => callbacksSearch(s),
  component: function TelesalesCallbacksRoute() {
    return (
      <Loading>
        <TelesalesLazy.CallbacksPage {...telesalesCallbacks.useSearch()} />
      </Loading>
    );
  },
});
const telesalesHistory = createRoute({
  getParentRoute: () => app,
  path: "/telesales/history",
  validateSearch: (s: Record<string, unknown>): HistorySearch => historySearch(s),
  component: function TelesalesHistoryRoute() {
    return (
      <Loading>
        <TelesalesLazy.CallHistoryPage {...telesalesHistory.useSearch()} />
      </Loading>
    );
  },
});

// Finance (plan `finance` phase 2, designs F0, J1, J2).
const financeOverview = createRoute({
  getParentRoute: () => app,
  path: "/finance",
  component: function FinanceOverviewRoute() {
    return (
      <Loading>
        <FinanceLazy.FinanceOverviewPage />
      </Loading>
    );
  },
});

const journals = createRoute({
  getParentRoute: () => app,
  path: "/finance/journals",
  validateSearch: (s: Record<string, unknown>): JournalsSearch => ({
    q: str(s.q),
    journal: str(s.journal),
    status: isEntryStatus(s.status) ? s.status : undefined,
    period: typeof s.period === "string" && /^\d{4}-\d{2}$/.test(s.period) ? s.period : undefined,
    branch: str(s.branch),
    account: str(s.account),
    after: str(s.after),
  }),
  component: function JournalsRoute() {
    return (
      <Loading>
        <FinanceLazy.JournalsPage {...journals.useSearch()} />
      </Loading>
    );
  },
});

const journalEntry = createRoute({
  getParentRoute: () => app,
  path: "/finance/journals/$entryId",
  component: function JournalEntryRoute() {
    const { entryId } = journalEntry.useParams();
    return (
      <Loading>
        <FinanceLazy.EntryPage key={entryId} entryId={entryId} />
      </Loading>
    );
  },
});

// Finance settings (plan `finance` phase 3, designs A3, A4).
const financeSettings = createRoute({
  getParentRoute: () => app,
  path: "/finance/settings",
  beforeLoad: () => {
    throw redirect({ to: "/finance/settings/accounts" });
  },
});

const financeAccountMapping = createRoute({
  getParentRoute: () => app,
  path: "/finance/settings/accounts",
  component: function FinanceAccountMappingRoute() {
    return (
      <Loading>
        <FinanceLazy.AccountMappingPage />
      </Loading>
    );
  },
});

const financeTax = createRoute({
  getParentRoute: () => app,
  path: "/finance/settings/tax",
  component: function FinanceTaxRoute() {
    return (
      <Loading>
        <FinanceLazy.TaxSettingsPage />
      </Loading>
    );
  },
});

const financeInvoicing = createRoute({
  getParentRoute: () => app,
  path: "/finance/settings/invoicing",
  component: function FinanceInvoicingRoute() {
    return (
      <Loading>
        <FinanceLazy.InvoicingSettingsPage />
      </Loading>
    );
  },
});

// Document details moved to Settings → Documents (plan purchase-order-documents E.3); the old
// address still opens them.
const financeDocuments = createRoute({
  getParentRoute: () => app,
  path: "/finance/settings/documents",
  beforeLoad: () => {
    throw redirect({ to: "/settings/documents" });
  },
});

// The workspace Settings module (plan purchase-order-documents E.3): Documents for now.
const settingsHome = createRoute({
  getParentRoute: () => app,
  path: "/settings",
  beforeLoad: () => {
    throw redirect({ to: "/settings/documents" });
  },
});

const settingsDocuments = createRoute({
  getParentRoute: () => app,
  path: "/settings/documents",
  component: function SettingsDocumentsRoute() {
    return (
      <Loading>
        <SettingsLazy.DocumentsSettingsPage />
      </Loading>
    );
  },
});

const settingsCompliance = createRoute({
  getParentRoute: () => app,
  path: "/settings/compliance",
  component: function SettingsComplianceRoute() {
    return (
      <Loading>
        <SettingsLazy.ComplianceSettingsPage />
      </Loading>
    );
  },
});

const settingsLocations = createRoute({
  getParentRoute: () => app,
  path: "/settings/locations",
  component: function SettingsLocationsRoute() {
    return (
      <Loading>
        <SettingsLazy.SitesLocationsPage />
      </Loading>
    );
  },
});

const settingsBranchPayments = createRoute({
  getParentRoute: () => app,
  path: "/settings/branch-payments",
  component: function SettingsBranchPaymentsRoute() {
    return (
      <Loading>
        <SettingsLazy.BranchPaymentsPage />
      </Loading>
    );
  },
});

const settingsPaymentChecker = createRoute({
  getParentRoute: () => app,
  path: "/settings/payment-checker",
  component: function SettingsPaymentCheckerRoute() {
    return (
      <Loading>
        <SettingsLazy.PaymentCheckerPage />
      </Loading>
    );
  },
});

const financeVatClasses = createRoute({
  getParentRoute: () => app,
  path: "/finance/settings/vat-classes",
  component: function FinanceVatClassesRoute() {
    return (
      <Loading>
        <FinanceLazy.VatClassesPage />
      </Loading>
    );
  },
});

const waitingPayments = createRoute({
  getParentRoute: () => app,
  path: "/finance/payments/waiting",
  component: function WaitingPaymentsRoute() {
    return (
      <Loading>
        <FinanceLazy.WaitingPage />
      </Loading>
    );
  },
});

const financeDay = createRoute({
  getParentRoute: () => app,
  path: "/finance/day",
  validateSearch: (s: Record<string, unknown>): { date?: string } => ({
    date: typeof s.date === "string" && /^\d{4}-\d{2}-\d{2}$/.test(s.date) ? s.date : undefined,
  }),
  component: function FinanceDayRoute() {
    return (
      <Loading>
        <FinanceLazy.FinanceDayPage date={financeDay.useSearch().date} />
      </Loading>
    );
  },
});

const isoDay = (v: unknown) =>
  typeof v === "string" && /^\d{4}-\d{2}-\d{2}$/.test(v) ? v : undefined;

const financeCloseDay = createRoute({
  getParentRoute: () => app,
  path: "/finance/close-day",
  validateSearch: (s: Record<string, unknown>): { branch?: string; day?: string } => ({
    branch: typeof s.branch === "string" ? s.branch : undefined,
    day: isoDay(s.day),
  }),
  component: function FinanceCloseDayRoute() {
    const search = financeCloseDay.useSearch();
    return (
      <Loading>
        <FinanceLazy.CloseDayPage branch={search.branch} day={search.day} />
      </Loading>
    );
  },
});

const financeReconciliation = createRoute({
  getParentRoute: () => app,
  path: "/finance/reconciliation",
  validateSearch: (s: Record<string, unknown>): { day?: string } => ({ day: isoDay(s.day) }),
  component: function FinanceReconciliationRoute() {
    return (
      <Loading>
        <FinanceLazy.ReconciliationPage day={financeReconciliation.useSearch().day} />
      </Loading>
    );
  },
});

const financeRefunds = createRoute({
  getParentRoute: () => app,
  path: "/finance/refunds",
  validateSearch: (s: Record<string, unknown>): RefundsSearch => ({
    show: s.show === "all" || isRefundStatus(s.show) ? s.show : undefined,
    after: str(s.after),
  }),
  component: function FinanceRefundsRoute() {
    return (
      <Loading>
        <FinanceLazy.RefundsPage {...financeRefunds.useSearch()} />
      </Loading>
    );
  },
});

const financeNewRefund = createRoute({
  getParentRoute: () => app,
  path: "/finance/refunds/new",
  validateSearch: (s: Record<string, unknown>): { customer?: string; line?: string } => ({
    customer: str(s.customer),
    line: str(s.line),
  }),
  component: function FinanceNewRefundRoute() {
    return (
      <Loading>
        <FinanceLazy.NewRefundPage {...financeNewRefund.useSearch()} />
      </Loading>
    );
  },
});

const financeRefund = createRoute({
  getParentRoute: () => app,
  path: "/finance/refunds/$refundId",
  component: function FinanceRefundRoute() {
    return (
      <Loading>
        <FinanceLazy.RefundPage id={financeRefund.useParams().refundId} />
      </Loading>
    );
  },
});

const financeCreditControl = createRoute({
  getParentRoute: () => app,
  path: "/finance/settings/credit-control",
  component: function FinanceCreditControlRoute() {
    return (
      <Loading>
        <FinanceLazy.CreditControlSettingsPage />
      </Loading>
    );
  },
});

// Credit control live (plan `finance` phase 8.7-8.9, designs F10b, F11, F12).
const creditProfile = createRoute({
  getParentRoute: () => app,
  path: "/finance/credit/$customerId",
  component: function CreditProfileRoute() {
    return (
      <Loading>
        <FinanceLazy.CreditProfilePage {...creditProfile.useParams()} />
      </Loading>
    );
  },
});

const collections = createRoute({
  getParentRoute: () => app,
  path: "/finance/collections",
  validateSearch: (s: Record<string, unknown>): CollectionsSearch => ({
    assignee: str(s.assignee),
    branch: str(s.branch),
    broken: s.broken === true || s.broken === "true" ? true : undefined,
    band: str(s.band),
    customer: str(s.customer),
  }),
  component: function CollectionsRoute() {
    return (
      <Loading>
        <FinanceLazy.CollectionsPage {...collections.useSearch()} />
      </Loading>
    );
  },
});

const writeOffs = createRoute({
  getParentRoute: () => app,
  path: "/finance/write-offs",
  validateSearch: (s: Record<string, unknown>): { status?: string } => ({ status: str(s.status) }),
  component: function WriteOffsRoute() {
    return (
      <Loading>
        <FinanceLazy.WriteOffsPage {...writeOffs.useSearch()} />
      </Loading>
    );
  },
});

const newWriteOff = createRoute({
  getParentRoute: () => app,
  path: "/finance/write-offs/new",
  validateSearch: (s: Record<string, unknown>): { customer?: string } => ({
    customer: str(s.customer),
  }),
  component: function NewWriteOffRoute() {
    return (
      <Loading>
        <FinanceLazy.NewWriteOffPage {...newWriteOff.useSearch()} />
      </Loading>
    );
  },
});

const writeOff = createRoute({
  getParentRoute: () => app,
  path: "/finance/write-offs/$writeOffId",
  component: function WriteOffRoute() {
    return (
      <Loading>
        <FinanceLazy.WriteOffPage {...writeOff.useParams()} />
      </Loading>
    );
  },
});

// Sales invoices and credit notes (plan `finance` phase 7.7-7.8, designs F1-F4).
const invoices = createRoute({
  getParentRoute: () => app,
  path: "/finance/invoices",
  validateSearch: (s: Record<string, unknown>): InvoicesSearch => ({
    q: str(s.q),
    status: isInvoiceStatus(s.status) ? s.status : undefined,
    site: str(s.site),
    customer: str(s.customer),
    from: str(s.from),
    to: str(s.to),
    after: str(s.after),
  }),
  component: function InvoicesRoute() {
    return (
      <Loading>
        <FinanceLazy.InvoicesPage {...invoices.useSearch()} />
      </Loading>
    );
  },
});

const readyToInvoice = createRoute({
  getParentRoute: () => app,
  path: "/finance/invoices/ready",
  validateSearch: (s: Record<string, unknown>): ReadySearch => ({
    site: str(s.site),
    customer: str(s.customer),
    from: str(s.from),
    to: str(s.to),
  }),
  component: function ReadyToInvoiceRoute() {
    return (
      <Loading>
        <FinanceLazy.ReadyToInvoicePage {...readyToInvoice.useSearch()} />
      </Loading>
    );
  },
});

const invoice = createRoute({
  getParentRoute: () => app,
  path: "/finance/invoices/$invoiceId",
  component: function InvoiceRoute() {
    const { invoiceId } = invoice.useParams();
    return (
      <Loading>
        <FinanceLazy.InvoicePage key={invoiceId} invoiceId={invoiceId} />
      </Loading>
    );
  },
});

const invoicePrint = createRoute({
  getParentRoute: () => app,
  path: "/finance/invoices/$invoiceId/print",
  component: function InvoicePrintRoute() {
    const { invoiceId } = invoicePrint.useParams();
    return (
      <Loading>
        <FinanceLazy.InvoicePrintPage invoiceId={invoiceId} />
      </Loading>
    );
  },
});

const creditNotes = createRoute({
  getParentRoute: () => app,
  path: "/finance/credit-notes",
  validateSearch: (s: Record<string, unknown>) => ({
    status: isCreditStatus(s.status) ? s.status : undefined,
    after: str(s.after),
  }),
  component: function CreditNotesRoute() {
    return (
      <Loading>
        <FinanceLazy.CreditNotesPage {...creditNotes.useSearch()} />
      </Loading>
    );
  },
});

const newCreditNote = createRoute({
  getParentRoute: () => app,
  path: "/finance/credit-notes/new",
  validateSearch: (s: Record<string, unknown>) => ({ invoice: str(s.invoice) }),
  component: function NewCreditNoteRoute() {
    const { invoice } = newCreditNote.useSearch();
    return (
      <Loading>
        <FinanceLazy.NewCreditNotePage key={invoice ?? "pick"} invoice={invoice} />
      </Loading>
    );
  },
});

const creditNote = createRoute({
  getParentRoute: () => app,
  path: "/finance/credit-notes/$creditNoteId",
  component: function CreditNoteRoute() {
    const { creditNoteId } = creditNote.useParams();
    return (
      <Loading>
        <FinanceLazy.CreditNotePage key={creditNoteId} creditNoteId={creditNoteId} />
      </Loading>
    );
  },
});

// Supplier bills (plan `finance` phase 4.2, designs P1, P2).
const bills = createRoute({
  getParentRoute: () => app,
  path: "/finance/bills",
  validateSearch: (s: Record<string, unknown>): BillsSearch => ({
    q: str(s.q),
    supplier: str(s.supplier),
    status: isBillStatus(s.status) ? s.status : undefined,
    due: s.due === "week" ? "week" : undefined,
    exceptions: s.exceptions === true || s.exceptions === "true" ? true : undefined,
    after: str(s.after),
  }),
  component: function BillsRoute() {
    return (
      <Loading>
        <FinanceLazy.BillsPage {...bills.useSearch()} />
      </Loading>
    );
  },
});

const newBill = createRoute({
  getParentRoute: () => app,
  path: "/finance/bills/new",
  component: function NewBillRoute() {
    return (
      <Loading>
        <FinanceLazy.NewBillPage />
      </Loading>
    );
  },
});

const bill = createRoute({
  getParentRoute: () => app,
  path: "/finance/bills/$billId",
  component: function BillRoute() {
    const { billId } = bill.useParams();
    return (
      <Loading>
        <FinanceLazy.BillPage key={billId} billId={billId} />
      </Loading>
    );
  },
});

// Payment runs and supplier ageing (plan `finance` phase 4.4, designs P3, P3p, P4).
const paymentRuns = createRoute({
  getParentRoute: () => app,
  path: "/finance/payment-runs",
  validateSearch: (s: Record<string, unknown>): RunsSearch => ({
    status: isRunStatus(s.status) ? s.status : undefined,
    after: str(s.after),
  }),
  component: function PaymentRunsRoute() {
    return (
      <Loading>
        <FinanceLazy.PaymentRunsPage {...paymentRuns.useSearch()} />
      </Loading>
    );
  },
});

const newPaymentRun = createRoute({
  getParentRoute: () => app,
  path: "/finance/payment-runs/new",
  component: function NewPaymentRunRoute() {
    return (
      <Loading>
        <FinanceLazy.NewPaymentRunPage />
      </Loading>
    );
  },
});

const paymentRun = createRoute({
  getParentRoute: () => app,
  path: "/finance/payment-runs/$runId",
  component: function PaymentRunRoute() {
    const { runId } = paymentRun.useParams();
    return (
      <Loading>
        <FinanceLazy.PaymentRunPage key={runId} runId={runId} />
      </Loading>
    );
  },
});

const remittance = createRoute({
  getParentRoute: () => app,
  path: "/finance/payment-runs/$runId/remittance/$supplierId",
  component: function RemittanceRoute() {
    const { runId, supplierId } = remittance.useParams();
    return (
      <Loading>
        <FinanceLazy.RemittancePage runId={runId} supplierId={supplierId} />
      </Loading>
    );
  },
});

const supplierAgeing = createRoute({
  getParentRoute: () => app,
  path: "/finance/payables/ageing",
  validateSearch: (s: Record<string, unknown>): AgeingSearch => ({
    as_of: str(s.as_of),
    supplier: str(s.supplier),
  }),
  component: function SupplierAgeingRoute() {
    return (
      <Loading>
        <FinanceLazy.SupplierAgeingPage {...supplierAgeing.useSearch()} />
      </Loading>
    );
  },
});

// Customer payments, the counter and opening invoices (plan `finance` phase 5.3, designs F5,
// F5s, F5c, F6).
const payments = createRoute({
  getParentRoute: () => app,
  path: "/finance/payments",
  validateSearch: (s: Record<string, unknown>): PaymentsSearch => ({
    search: str(s.search),
    method: isMethod(s.method) ? s.method : undefined,
    status: isPaymentStatus(s.status) ? s.status : undefined,
    branch: str(s.branch),
    from: str(s.from),
    to: str(s.to),
    after: str(s.after),
    payment: str(s.payment),
  }),
  component: function PaymentsRoute() {
    return (
      <Loading>
        <FinanceLazy.PaymentsPage {...payments.useSearch()} />
      </Loading>
    );
  },
});

const newPayment = createRoute({
  getParentRoute: () => app,
  path: "/finance/payments/new",
  validateSearch: (s: Record<string, unknown>): { customer?: string } => ({
    customer: str(s.customer),
  }),
  component: function NewPaymentRoute() {
    return (
      <Loading>
        <FinanceLazy.RecordPaymentPage {...newPayment.useSearch()} />
      </Loading>
    );
  },
});

const paymentReceipt = createRoute({
  getParentRoute: () => app,
  path: "/finance/payments/$paymentId/receipt",
  component: function PaymentReceiptRoute() {
    const { paymentId } = paymentReceipt.useParams();
    return (
      <Loading>
        <FinanceLazy.ReceiptPage key={paymentId} paymentId={paymentId} />
      </Loading>
    );
  },
});

const counter = createRoute({
  getParentRoute: () => app,
  path: "/finance/counter",
  component: function CounterRoute() {
    return (
      <Loading>
        <FinanceLazy.CounterPage />
      </Loading>
    );
  },
});

const openingInvoices = createRoute({
  getParentRoute: () => app,
  path: "/finance/opening-invoices",
  validateSearch: (s: Record<string, unknown>): OpeningSearch => ({ file: str(s.file) }),
  component: function OpeningInvoicesRoute() {
    return (
      <Loading>
        <FinanceLazy.OpeningInvoicesPage {...openingInvoices.useSearch()} />
      </Loading>
    );
  },
});

// M-Pesa and bank matching, the cheque register (plan `finance` phase 6, designs F7, F8).
const QUEUE_NAMES = ["suggested", "unmatched", "matched", "set_aside", "bounced"] as const;
const matchingSearch = (s: Record<string, unknown>): MatchingSearch => ({
  journal: str(s.journal),
  queue: QUEUE_NAMES.find((q) => q === s.queue),
});

const mpesaMatching = createRoute({
  getParentRoute: () => app,
  path: "/finance/matching/mpesa",
  validateSearch: matchingSearch,
  component: function MpesaMatchingRoute() {
    return (
      <Loading>
        <FinanceLazy.MatchingPage {...mpesaMatching.useSearch()} source="mpesa" />
      </Loading>
    );
  },
});

const bankMatching = createRoute({
  getParentRoute: () => app,
  path: "/finance/matching/bank",
  validateSearch: matchingSearch,
  component: function BankMatchingRoute() {
    return (
      <Loading>
        <FinanceLazy.MatchingPage {...bankMatching.useSearch()} source="bank" />
      </Loading>
    );
  },
});

const cheques = createRoute({
  getParentRoute: () => app,
  path: "/finance/cheques",
  component: function ChequesRoute() {
    return (
      <Loading>
        <FinanceLazy.ChequesPage />
      </Loading>
    );
  },
});

// Month end: close, journal export, manual adjustments (plan `finance` phase 9, A1, A2, J3).
const MONTH = /^\d{4}-(0[1-9]|1[0-2])$/;
const monthSearch = (s: Record<string, unknown>) => ({
  month: typeof s.month === "string" && MONTH.test(s.month) ? s.month : undefined,
});

const monthEnd = createRoute({
  getParentRoute: () => app,
  path: "/finance/close",
  validateSearch: monthSearch,
  component: function MonthEndRoute() {
    return (
      <Loading>
        <FinanceLazy.MonthEndPage {...monthEnd.useSearch()} />
      </Loading>
    );
  },
});

const journalExport = createRoute({
  getParentRoute: () => app,
  path: "/finance/export",
  validateSearch: monthSearch,
  component: function JournalExportRoute() {
    return (
      <Loading>
        <FinanceLazy.JournalExportPage {...journalExport.useSearch()} />
      </Loading>
    );
  },
});

const manualAdjustments = createRoute({
  getParentRoute: () => app,
  path: "/finance/adjustments",
  validateSearch: (s: Record<string, unknown>) => ({
    status: isAdjustmentStatus(s.status) ? s.status : undefined,
  }),
  component: function AdjustmentsRoute() {
    return (
      <Loading>
        <FinanceLazy.AdjustmentsPage {...manualAdjustments.useSearch()} />
      </Loading>
    );
  },
});

const newManualAdjustment = createRoute({
  getParentRoute: () => app,
  path: "/finance/adjustments/new",
  validateSearch: (s: Record<string, unknown>) => ({ line: str(s.line) }),
  component: function NewAdjustmentRoute() {
    return (
      <Loading>
        <FinanceLazy.NewAdjustmentPage {...newManualAdjustment.useSearch()} />
      </Loading>
    );
  },
});

const manualAdjustment = createRoute({
  getParentRoute: () => app,
  path: "/finance/adjustments/$adjustmentId",
  component: function AdjustmentRoute() {
    return (
      <Loading>
        <FinanceLazy.AdjustmentPage {...manualAdjustment.useParams()} />
      </Loading>
    );
  },
});

// Statements and receivables ageing (plan `finance` phase 5.4, designs F9, F9p, F10).
const flag = (v: unknown) => (v === true || v === "true" ? true : undefined);

const statements = createRoute({
  getParentRoute: () => app,
  path: "/finance/statements",
  validateSearch: (s: Record<string, unknown>): StatementSearch => ({
    customer: str(s.customer),
    from: str(s.from),
    to: str(s.to),
  }),
  component: function StatementsRoute() {
    return (
      <Loading>
        <FinanceLazy.StatementPage {...statements.useSearch()} />
      </Loading>
    );
  },
});

// Statement runs (finance gaps G2; design F9r).
const statementRuns = createRoute({
  getParentRoute: () => app,
  path: "/finance/statements/runs",
  component: function StatementRunsRoute() {
    return (
      <Loading>
        <FinanceLazy.StatementRunsPage />
      </Loading>
    );
  },
});

const statementRun = createRoute({
  getParentRoute: () => app,
  path: "/finance/statements/runs/$runId",
  component: function StatementRunRoute() {
    const { runId } = statementRun.useParams();
    return (
      <Loading>
        <FinanceLazy.StatementRunPage runId={runId} />
      </Loading>
    );
  },
});

const statementRunPrint = createRoute({
  getParentRoute: () => app,
  path: "/finance/statements/runs/$runId/print",
  component: function StatementRunPrintRoute() {
    const { runId } = statementRunPrint.useParams();
    return (
      <Loading>
        <FinanceLazy.StatementRunPrintPage runId={runId} />
      </Loading>
    );
  },
});

const statementPrint = createRoute({
  getParentRoute: () => app,
  path: "/finance/statements/$customerId/print",
  validateSearch: (s: Record<string, unknown>): { from?: string; to?: string } => ({
    from: str(s.from),
    to: str(s.to),
  }),
  component: function StatementPrintRoute() {
    const { customerId } = statementPrint.useParams();
    const { from, to } = statementPrint.useSearch();
    return (
      <Loading>
        <FinanceLazy.StatementPrintPage customerId={customerId} from={from} to={to} />
      </Loading>
    );
  },
});

const receivablesAgeing = createRoute({
  getParentRoute: () => app,
  path: "/finance/ageing",
  validateSearch: (s: Record<string, unknown>): ReceivablesSearch => ({
    branch: str(s.branch),
    over_limit: flag(s.over_limit),
    overdue: flag(s.overdue),
    customer: str(s.customer),
    band: str(s.band),
  }),
  component: function ReceivablesAgeingRoute() {
    return (
      <Loading>
        <FinanceLazy.AgeingPage {...receivablesAgeing.useSearch()} />
      </Loading>
    );
  },
});

const tasks = createRoute({
  getParentRoute: () => app,
  path: "/tasks",
  validateSearch: (s: Record<string, unknown>): TasksSearch => ({
    view: isTaskView(s.view) && s.view !== "waiting" ? s.view : undefined,
    type: isTaskType(s.type) ? s.type : undefined,
    branch: str(s.branch),
  }),
  component: function TasksRoute() {
    return (
      <Loading>
        <TasksLazy.TasksPage {...tasks.useSearch()} />
      </Loading>
    );
  },
});

const routeTree = root.addChildren([
  index,
  signIn,
  callback,
  authError,
  signedOut,
  sessionExpired,
  notSetUp,
  suspended,
  driverRun,
  app.addChildren([
    selectBranch,
    workspace,
    moduleRoute,
    products,
    productDetail,
    catalogue,
    newDraft,
    record,
    editDraft,
    reviewQueue,
    importHome,
    importMappings,
    importRun,
    stockAdjust,
    adjustments,
    orders,
    newOrder,
    order,
    editOrder,
    orderDocument,
    orderEmail,
    receipts,
    newReceipt,
    receipt,
    editReceipt,
    suppliers,
    supplier,
    quarantine,
    priceLists,
    pricingSettings,
    priceImport,
    newPriceChange,
    priceChange,
    transfers,
    newTransfer,
    transfer,
    stockTake,
    newCount,
    stockCount,
    categoriesAndUnits,
    newProduct,
    editProduct,
    batchesRoute,
    lookupRoute,
    inventoryHome,
    inventoryStock,
    inventoryMovements,
    inventoryProduct,
    ...MOVED,
    customers,
    newCustomer,
    agreements,
    newAgreement,
    agreement,
    amendAgreement,
    customerImport,
    creditControl,
    limitRequests,
    limitRequest,
    balanceUploads,
    customer,
    editCustomer,
    financeOverview,
    journals,
    journalEntry,
    financeSettings,
    financeAccountMapping,
    financeTax,
    financeInvoicing,
    financeDocuments,
    settingsHome,
    settingsDocuments,
    settingsCompliance,
    settingsBranchPayments,
    settingsPaymentChecker,
    settingsLocations,
    financeCreditControl,
    financeVatClasses,
    waitingPayments,
    financeDay,
    financeCloseDay,
    financeReconciliation,
    financeRefunds,
    financeNewRefund,
    financeRefund,
    creditProfile,
    collections,
    writeOffs,
    newWriteOff,
    writeOff,
    balanceHold,
    invoices,
    readyToInvoice,
    invoice,
    invoicePrint,
    creditNotes,
    newCreditNote,
    creditNote,
    bills,
    newBill,
    bill,
    paymentRuns,
    newPaymentRun,
    paymentRun,
    remittance,
    supplierAgeing,
    payments,
    newPayment,
    paymentReceipt,
    counter,
    openingInvoices,
    mpesaMatching,
    bankMatching,
    cheques,
    monthEnd,
    journalExport,
    manualAdjustments,
    newManualAdjustment,
    manualAdjustment,
    statements,
    statementRuns,
    statementRun,
    statementRunPrint,
    statementPrint,
    receivablesAgeing,
    salesHome,
    salesCustomers,
    salesCustomer,
    salesOrders,
    newSalesOrder,
    salesOrder,
    editSalesOrder,
    reviewSalesOrder,
    salesOrderApproval,
    printSalesOrder,
    salesBackorders,
    warehouseBoard,
    warehouseScan,
    warehousePutAway,
    warehouseTasks,
    warehouseTask,
    pickBins,
    productGaps,
    pickList,
    packOrder,
    deliveryNote,
    dispatchReady,
    deliveryRuns,
    deliveryRun,
    telesalesDesk,
    telesalesCall,
    telesalesCallbacks,
    telesalesHistory,
    tasks,
  ]),
]);

export function createAppRouter() {
  return createRouter({ routeTree, defaultPreload: "intent", scrollRestoration: true });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: ReturnType<typeof createAppRouter>;
  }
}
