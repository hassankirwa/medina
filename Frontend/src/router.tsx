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
import { isTransferStatus } from "./features/transfers/labels";
import type { NewTransferSearch } from "./features/transfers/NewTransferPage";
import type { TransfersSearch } from "./features/transfers/TransfersPage";
import * as CustomersLazy from "./features/customers/lazy";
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
    if (params.moduleId === "sales-orders") throw redirect({ to: "/sales/orders" });
    if (params.moduleId === "telesales") throw redirect({ to: "/telesales" });
    // Data Import was a module of its own until 2026-11-27; it is now Products → Import.
    if (params.moduleId === "data-import") throw redirect({ to: "/products/import" });
    if (params.moduleId === "procurement") throw redirect({ to: "/procurement" });
    if (params.moduleId === "suppliers") throw redirect({ to: "/procurement/suppliers" });
    if (params.moduleId === "quality") throw redirect({ to: "/procurement/quarantine" });
    if (params.moduleId === "warehouse") throw redirect({ to: "/warehouse" });
    if (params.moduleId === "dispatch") throw redirect({ to: "/dispatch" });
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
const placeholderRoute = (path: string, section: "prices" | "stocktake" | "categories") =>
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
const stockTake = placeholderRoute("/products/stock-take", "stocktake");
const categoriesAndUnits = placeholderRoute("/products/categories", "categories");

// Stock adjustment (StockAdjust design): branch and pack in the URL.
const stockAdjust = createRoute({
  getParentRoute: () => app,
  path: "/products/p/$productId/adjust",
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
  path: "/products/adjustments",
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
  component: function OrderRoute() {
    const { orderId } = order.useParams();
    return (
      <Loading>
        <Procurement.OrderPage key={orderId} orderId={orderId} />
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
  path: "/products/batches",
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
  path: "/products/lookup",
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
  path: "/products/transfers",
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
  path: "/products/transfers/new",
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
  path: "/products/transfers/$transferId",
  component: function TransferRoute() {
    const { transferId } = transfer.useParams();
    return (
      <Loading>
        <ProductsLazy.TransferPage key={transferId} id={transferId} />
      </Loading>
    );
  },
});

// Customers module (sales slice 1, designs S1–S3): filters in the URL; the detail's tab too.
const customers = createRoute({
  getParentRoute: () => app,
  path: "/customers",
  validateSearch: (s: Record<string, unknown>): CustomersSearch => ({
    q: str(s.q),
    branch: str(s.branch),
    type: isCustomerType(s.type) ? s.type : undefined,
    route: str(s.route),
    status: isCustomerStatus(s.status) ? s.status : undefined,
    over: s.over === true || s.over === "true" ? true : undefined,
  }),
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
  component: function SalesOrderRoute() {
    const { orderId } = salesOrder.useParams();
    return (
      <Loading>
        <SalesLazy.OrderPage key={orderId} id={orderId} />
      </Loading>
    );
  },
});
const editSalesOrder = createRoute({
  getParentRoute: () => app,
  path: "/sales/orders/$orderId/edit",
  component: function EditSalesOrderRoute() {
    const { orderId } = editSalesOrder.useParams();
    return (
      <Loading>
        <SalesLazy.EditOrderPage key={orderId} id={orderId} />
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
  validateSearch: (s: Record<string, unknown>): { customer?: string } => ({
    customer: str(s.customer),
  }),
  component: function TelesalesDeskRoute() {
    const { customer } = telesalesDesk.useSearch();
    return (
      <Loading>
        <TelesalesLazy.CallDeskPage key={customer ?? ""} customer={customer} />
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
    categoriesAndUnits,
    newProduct,
    editProduct,
    batchesRoute,
    lookupRoute,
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
    salesOrders,
    newSalesOrder,
    salesOrder,
    editSalesOrder,
    reviewSalesOrder,
    salesOrderApproval,
    printSalesOrder,
    salesBackorders,
    warehouseBoard,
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
