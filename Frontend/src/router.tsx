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
  component: function ModuleRoute() {
    return <ModulePage moduleId={moduleRoute.useParams().moduleId} />;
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
  app.addChildren([selectBranch, workspace, moduleRoute]),
]);

export function createAppRouter() {
  return createRouter({ routeTree, defaultPreload: "intent", scrollRestoration: true });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: ReturnType<typeof createAppRouter>;
  }
}
