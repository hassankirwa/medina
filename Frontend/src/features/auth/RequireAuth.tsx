import { Navigate, Outlet, useLocation } from "@tanstack/react-router";
import { RefreshCw, WifiOff } from "lucide-react";
import { useEffect, useRef } from "react";
import { useAuth } from "../../auth/useAuth";
import { Spinner } from "../../components/Spinner";
import { StatusScreen } from "../../components/StatusScreen";
import { AuthLayout } from "../../layout/AuthLayout";
import { MeContext } from "../me/MeContext";
import { needsBranchChoice, selectableBranches } from "../me/access";
import { useMe, useSelectWorkingBranch } from "../me/api";

/**
 * Redirect once. While the router transitions, this component can render again
 * with the new URL already in place; navigating again would loop forever.
 */
function Go({ to, redirect }: { to: string; redirect?: string }) {
  const { pathname } = useLocation();
  if (pathname === to) return null;
  return <Navigate to={to} search={redirect ? { redirect } : {}} replace />;
}

function FullPageWait({ label }: { label: string }) {
  return (
    <AuthLayout>
      <p className="flex items-center justify-center gap-2 py-6" role="status">
        <Spinner className="size-5 text-brand-600" /> {label}
      </p>
    </AuthLayout>
  );
}

/**
 * Gate for the signed-in app: a session, a Medina account (`GET /me`) and,
 * when the user has several branches, a chosen working branch.
 * Each failure goes to its own screen instead of a generic error.
 */
export function RequireAuth() {
  const auth = useAuth();
  const location = useLocation();
  const here = location.href;

  if (auth.status === "loading") return <FullPageWait label="Opening Medina…" />;
  if (auth.expired) return <Go to="/session-expired" redirect={here} />;
  if (auth.status === "signedOut") return <Go to="/sign-in" redirect={here} />;
  return <SignedIn here={here} pathname={location.pathname} />;
}

function SignedIn({ here, pathname }: { here: string; pathname: string }) {
  const me = useMe();
  const select = useSelectWorkingBranch();
  const autoSelected = useRef(false);
  const data = me.data;

  // One accessible branch and none chosen: choose it rather than ask.
  const only = data && data.working_branch_id == null ? selectableBranches(data) : [];
  const autoBranch = only.length === 1 ? only[0] : undefined;
  useEffect(() => {
    if (autoBranch && !autoSelected.current) {
      autoSelected.current = true;
      select.mutate(autoBranch.id);
    }
  }, [autoBranch, select]);

  if (me.isPending) return <FullPageWait label="Opening your workspace…" />;

  if (me.error) {
    switch (me.error.code) {
      case "ACCOUNT_NOT_PROVISIONED":
        return <Go to="/account/not-set-up" />;
      case "ACCOUNT_DISABLED":
        return <Go to="/account/suspended" />;
      case "UNAUTHENTICATED":
        return <Go to="/session-expired" redirect={here} />;
      default:
        return (
          <AuthLayout>
            <StatusScreen
              icon={WifiOff}
              tone="danger"
              title="Medina can't be reached"
              actions={
                <button
                  type="button"
                  className="btn btn-primary w-full"
                  onClick={() => void me.refetch()}
                >
                  <RefreshCw className="size-5" /> Try again
                </button>
              }
            >
              <p>{me.error.message}</p>
              {me.error.requestId && (
                <p className="text-xs text-ink-subtle">Reference: {me.error.requestId}</p>
              )}
            </StatusScreen>
          </AuthLayout>
        );
    }
  }

  if (autoBranch && select.isPending) return <FullPageWait label="Opening your workspace…" />;

  const onSelectPage = pathname === "/select-branch";
  if (needsBranchChoice(me.data) && !onSelectPage) {
    return <Go to="/select-branch" redirect={here} />;
  }

  return (
    <MeContext.Provider value={me.data}>
      <Outlet />
    </MeContext.Provider>
  );
}
