import clsx from "clsx";
import type { ReactNode } from "react";

export function Pill({ tone, children }: { tone: string; children: ReactNode }) {
  return (
    <span className={clsx("chip px-2.5 py-0.5 text-xs whitespace-nowrap", tone)}>{children}</span>
  );
}
