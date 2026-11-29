import clsx from "clsx";
import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";

type Tone = "info" | "warning" | "danger" | "success";

const tones: Record<Tone, string> = {
  info: "bg-info-50 text-brand-600",
  warning: "bg-warning-50 text-warning",
  danger: "bg-danger-50 text-danger",
  success: "bg-success-50 text-success",
};

/** Icon, title, message and actions: the body of every auth and system-state screen. */
export function StatusScreen({
  icon: Icon,
  tone = "info",
  title,
  children,
  actions,
}: {
  icon: LucideIcon;
  tone?: Tone;
  title: string;
  children?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="text-center">
      <div
        className={clsx("mx-auto mb-4 grid size-14 place-items-center rounded-2xl", tones[tone])}
      >
        <Icon aria-hidden className="size-7" />
      </div>
      <h1 className="text-2xl font-extrabold tracking-tight sm:text-[1.75rem]">{title}</h1>
      {children && <div className="mt-2 space-y-2 text-[0.975rem] leading-relaxed">{children}</div>}
      {actions && <div className="mt-7 flex flex-col gap-3">{actions}</div>}
    </div>
  );
}
