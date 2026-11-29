//! Auth outcomes that aren't the sign-in form itself.

import { Link } from "@tanstack/react-router";
import { ArrowRight, CircleAlert, Hourglass, LogOut, ShieldAlert, UserRoundX } from "lucide-react";
import { useAuth } from "../../auth/useAuth";
import { StatusScreen } from "../../components/StatusScreen";
import { AuthLayout } from "../../layout/AuthLayout";

function SignInAgain({ returnTo, label = "Sign in again" }: { returnTo?: string; label?: string }) {
  const { signIn } = useAuth();
  return (
    <button
      type="button"
      className="btn btn-primary w-full"
      onClick={() => void signIn({ returnTo })}
    >
      {label} <ArrowRight className="size-5" />
    </button>
  );
}

export function SignedOutPage() {
  return (
    <AuthLayout>
      <StatusScreen
        icon={LogOut}
        title="You've signed out"
        actions={<SignInAgain label="Sign in" />}
      >
        <p>Your Medina session has ended on this device.</p>
        <p className="text-sm text-ink-subtle">On a shared computer, close the browser too.</p>
      </StatusScreen>
    </AuthLayout>
  );
}

export function SessionExpiredPage({ redirect }: { redirect?: string }) {
  return (
    <AuthLayout>
      <StatusScreen
        icon={Hourglass}
        tone="warning"
        title="Your session has ended"
        actions={<SignInAgain returnTo={redirect} />}
      >
        <p>
          For your security, Medina signs you out after a period without activity, or when you sign
          out elsewhere.
        </p>
        <p className="text-sm text-ink-subtle">Sign in again to continue where you were.</p>
      </StatusScreen>
    </AuthLayout>
  );
}

function SignOutButton() {
  const { signOut } = useAuth();
  return (
    <button type="button" className="btn btn-outline w-full" onClick={() => void signOut()}>
      Use a different account
    </button>
  );
}

export function NotSetUpPage() {
  const { user } = useAuth();
  return (
    <AuthLayout>
      <StatusScreen
        icon={UserRoundX}
        tone="warning"
        title="Your account isn't set up yet"
        actions={<SignOutButton />}
      >
        <p>
          You signed in
          {user?.email ? (
            <>
              {" "}
              as <strong className="text-ink">{user.email}</strong>
            </>
          ) : null}
          , but this account has no access to Medina.
        </p>
        <p className="text-sm text-ink-subtle">
          Ask your administrator to invite this email address. If you were invited with a different
          email, sign in with that one.
        </p>
      </StatusScreen>
    </AuthLayout>
  );
}

export function SuspendedPage() {
  return (
    <AuthLayout>
      <StatusScreen
        icon={ShieldAlert}
        tone="danger"
        title="Your account is suspended"
        actions={<SignOutButton />}
      >
        <p>An administrator has paused access for this account.</p>
        <p className="text-sm text-ink-subtle">
          Contact your administrator if you think this is a mistake.
        </p>
      </StatusScreen>
    </AuthLayout>
  );
}

export function AuthErrorPage() {
  return (
    <AuthLayout>
      <StatusScreen
        icon={CircleAlert}
        tone="danger"
        title="We couldn't sign you in"
        actions={
          <>
            <SignInAgain label="Try again" />
            <Link to="/signed-out" className="btn btn-ghost w-full">
              Cancel
            </Link>
          </>
        }
      >
        <p>The sign-in didn't complete. The link may have expired or been used already.</p>
      </StatusScreen>
    </AuthLayout>
  );
}
