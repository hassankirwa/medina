import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { moduleAccents } from "./moduleAccents";
import { moduleLink, type ModuleDef } from "./modules";

/**
 * A glossy blue tile with a white line icon (one red detail) and the module name
 * under it. Hover, keyboard focus and the search's first match glow. Later-phase
 * modules are muted.
 */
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
      {...moduleLink(m.id)}
      data-highlighted={highlighted || undefined}
      className="group flex flex-col items-center gap-2.5 rounded-2xl p-2 text-center outline-none sm:gap-3"
    >
      <span
        className={clsx(
          "relative grid h-[4.25rem] w-[4.75rem] place-items-center overflow-hidden rounded-[1.1rem] transition duration-200 group-hover:-translate-y-0.5 sm:h-[5.25rem] sm:w-24 sm:rounded-[1.35rem]",
          later
            ? "border-2 border-dashed border-brand-300 bg-white/60"
            : [
                "bg-[linear-gradient(180deg,#2f72f0_0%,#1550d6_45%,#0a3fa8_100%)] shadow-tile",
                "group-hover:shadow-tile-hover group-focus-visible:shadow-tile-hover group-data-[highlighted]:shadow-tile-hover",
              ],
        )}
      >
        {!later && (
          <>
            {/* Top sheen and a faint lower bounce light, as on the design's tiles. */}
            <span
              aria-hidden
              className="absolute inset-x-0 top-0 h-1/2 bg-gradient-to-b from-white/30 to-white/0"
            />
            <span
              aria-hidden
              className="absolute inset-x-3 bottom-0 h-1/3 rounded-full bg-brand-400/40 blur-md"
            />
          </>
        )}
        <Icon
          aria-hidden
          strokeWidth={1.6}
          className={clsx(
            "relative size-10 drop-shadow-[0_1px_1px_rgb(10_40_110/0.35)] sm:size-12",
            later ? "text-brand-400" : "text-white",
          )}
        >
          {moduleAccents[m.id]}
        </Icon>
      </span>
      <span
        className={clsx(
          "text-[0.95rem] leading-tight font-bold sm:text-lg",
          later ? "text-ink-muted" : "text-ink group-hover:text-brand-700",
        )}
      >
        {m.label}
      </span>
    </Link>
  );
}
