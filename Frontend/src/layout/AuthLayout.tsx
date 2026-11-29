import { Lock } from "lucide-react";
import type { ReactNode } from "react";
import { Logo } from "../components/Logo";
import { WaveBackground } from "../components/WaveBackground";

/** The "Centered Medina Remedies Sign-In" frame, shared by every auth screen. */
export function AuthLayout({ children, top }: { children: ReactNode; top?: ReactNode }) {
  return (
    <div className="flex min-h-dvh flex-col px-4 py-6 sm:py-10">
      <WaveBackground />
      <div className="mx-auto flex w-full max-w-6xl items-center">{top}</div>
      <main className="flex flex-1 items-center justify-center py-6">
        <div className="glass w-full max-w-[29rem] px-6 py-8 sm:px-10 sm:py-10">
          <Logo className="mx-auto mb-6 w-36 sm:w-44" />
          {children}
        </div>
      </main>
      <footer className="flex items-center justify-center gap-2 text-sm text-ink-muted">
        <Lock aria-hidden className="size-4" />
        Secure access · Medina Remedies Limited
      </footer>
    </div>
  );
}
