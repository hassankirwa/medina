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
import {
  CataloguePage,
  EditDraftPage,
  Loading,
  NewDraftPage,
  ProductBrowserPage,
  ProductDetailPage,
  RecordPage,
  ReviewQueuePage,
} from "./features/products/lazy";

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
  validateSearch: (s: Record<string, unknown>): { q?: string } => ({
    q: typeof s.q === "string" && s.q !== "" ? s.q : undefined,
  }),
  component: function ProductsRoute() {
    return (
      <Loading>
        <ProductBrowserPage q={products.useSearch().q} />
      </Loading>
    );
  },
});

const productDetail = createRoute({
  getParentRoute: () => app,
  path: "/products/p/$productId",
  component: function ProductDetailRoute() {
    return (
      <Loading>
        <ProductDetailPage productId={productDetail.useParams().productId} />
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
