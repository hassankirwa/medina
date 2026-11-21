import { ArrowRight } from "lucide-react";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { useAuth } from "../../auth/useAuth";
import { Spinner } from "../../components/Spinner";
import { AuthLayout } from "../../layout/AuthLayout";

// Vite replaces MODE at build time, so production bundles drop the personas entirely.
const MockSignIn =
  import.meta.env.MODE === "mock" ? lazy(() => import("../../mocks/MockSignIn")) : null;

/**
 * Real sign-in happens on Keycloak's page (themed from the sign-in design,
 * Backend/deploy/keycloak/themes/medina). This route sends the browser there;
 * in mock mode it offers synthetic personas instead.
 */
export function SignInPage({ redirect }: { redirect?: string }) {
  if (MockSignIn) {
    return (
      <Suspense>
        <MockSignIn redirect={redirect} />
      </Suspense>
    );
  }
  return <KeycloakRedirect redirect={redirect} />;
}

function KeycloakRedirect({ redirect }: { redirect?: string }) {
  const { signIn } = useAuth();
  const [failed, setFailed] = useState(false);
  const started = useRef(false);

  const go = () => {
    setFailed(false);
    signIn({ returnTo: redirect }).catch(() => setFailed(true));
  };

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    signIn({ returnTo: redirect }).catch(() => setFailed(true));
  }, [signIn, redirect]);

  return (
    <AuthLayout>
      <div className="text-center">
        <h1 className="text-[1.75rem] font-extrabold tracking-tight sm:text-3xl">Welcome back</h1>
        <p className="mt-1 text-[1.05rem]">Sign in to your Medina workspace.</p>
        {failed ? (
          <div className="mt-7 space-y-4">
            <p role="alert" className="rounded-control bg-danger-50 px-4 py-3 text-sm text-danger">
              The sign-in service didn't answer. Check your connection and try again.
            </p>
            <button type="button" className="btn btn-primary w-full" onClick={go}>
              Try again <ArrowRight className="size-5" />
            </button>
          </div>
        ) : (
          <p className="mt-7 flex items-center justify-center gap-2" role="status">
            <Spinner className="size-5 text-brand-600" /> Taking you to secure sign-in…
          </p>
        )}
      </div>
    </AuthLayout>
  );
}
