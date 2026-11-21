import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import type { ModuleDef } from "./modules";

/** A blue tile with a white line icon and the module name under it. Later-phase modules are muted. */
export function ModuleTile({
  module: m,
  highlighted,
}: {
  module: ModuleDef;
  highlighted?: boolean;
}) {
  const Icon = m.icon;
  const later = m.phase === "later";
  return (
    <Link
      to="/m/$moduleId"
      params={{ moduleId: m.id }}
      data-highlighted={highlighted || undefined}
      className="group flex flex-col items-center gap-3 rounded-2xl p-2 text-center outline-none focus-visible:outline-2 focus-visible:outline-brand-500"
    >
      <span
        className={clsx(
          "relative grid size-[4.5rem] place-items-center rounded-[1.35rem] transition duration-200 group-hover:-translate-y-0.5 sm:size-24 sm:rounded-3xl",
          later
            ? "border-2 border-dashed border-brand-300 bg-white/60"
            : "bg-gradient-to-b from-brand-500 to-brand-700 shadow-tile group-hover:shadow-tile-hover group-data-[highlighted]:shadow-tile-hover",
        )}
      >
        {!later && (
          <span
            aria-hidden
            className="absolute inset-x-2 top-1.5 h-1/3 rounded-t-[1.1rem] bg-gradient-to-b from-white/25 to-transparent sm:rounded-t-[1.4rem]"
          />
        )}
        <Icon
          aria-hidden
          strokeWidth={1.75}
          className={clsx("relative size-9 sm:size-11", later ? "text-brand-400" : "text-white")}
        />
      </span>
      <span
        className={clsx(
          "text-[0.95rem] leading-tight font-bold sm:text-lg",
          later ? "text-ink-muted" : "text-ink",
        )}
      >
        {m.label}
      </span>
    </Link>
  );
}
