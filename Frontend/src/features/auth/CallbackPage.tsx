import { useNavigate } from "@tanstack/react-router";
import { useEffect, useRef } from "react";
import { useAuth } from "../../auth/useAuth";
import { Spinner } from "../../components/Spinner";
import { AuthLayout } from "../../layout/AuthLayout";

/** Keycloak redirects here with an authorization code; exchange it and move on. */
export function CallbackPage() {
  const { completeSignIn } = useAuth();
  const navigate = useNavigate();
  const ran = useRef(false);

  useEffect(() => {
    // The code is single-use: React's dev double-effect must not redeem it twice.
    if (ran.current) return;
    ran.current = true;
    completeSignIn()
      .then((returnTo) => navigate({ to: returnTo, replace: true }))
      .catch(() => navigate({ to: "/auth/error", replace: true }));
  }, [completeSignIn, navigate]);

  return (
    <AuthLayout>
      <p className="flex items-center justify-center gap-2 py-6" role="status">
        <Spinner className="size-5 text-brand-600" /> Signing you in…
      </p>
    </AuthLayout>
  );
}
