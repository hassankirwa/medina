//! The branded look the PDFs have (plan purchase-order-documents E.3), for the document screens
//! (purchase order, invoice) and the Settings → Documents preview: a band in the brand colour
//! with the logo on a white panel and the name and contacts in a contrasting colour; the title,
//! table header and total in the brand colour; striped rows; and the logo as a faint centred
//! watermark under the content. Colours come from `lib/color.ts` as CSS custom properties, and
//! printing keeps them (`.branded-doc` in `styles.css`).

import clsx from "clsx";
import type { CSSProperties, ReactNode } from "react";
import { brandVars } from "../../lib/color";

/** Table header cells and the total: the brand colour with its contrasting text. */
export const BRAND_FILL = "bg-(--doc-brand) text-(--doc-on-brand)";
/** Every other body row, lightly tinted. */
export const STRIPED_ROW = "even:bg-(--doc-stripe)";
/** The document title. */
export const BRAND_TITLE = "text-(--doc-title)";

/** A branded document's frame: its colours, print colour handling and the watermark. */
export function BrandedArticle({
  color,
  logo,
  watermark,
  className,
  children,
  ...rest
}: {
  color: string | null | undefined;
  logo: string | null | undefined;
  watermark: boolean | undefined;
  className?: string;
  children: ReactNode;
  "aria-label"?: string;
  "data-style"?: string;
}) {
  return (
    <article
      {...rest}
      className={clsx("branded-doc relative isolate", className)}
      style={brandVars(color) as CSSProperties}
    >
      {logo && watermark !== false && (
        <div
          aria-hidden
          data-testid="doc-watermark"
          className="pointer-events-none absolute inset-0 -z-10 bg-center bg-no-repeat opacity-[0.06]"
          style={{ backgroundImage: `url("${logo}")`, backgroundSize: "min(70%, 30rem)" }}
        />
      )}
      {children}
    </article>
  );
}

/** The band: logo on a white panel, then the organization's name and up to three lines. */
export function BrandBand({
  name,
  logo,
  lines,
  testId,
}: {
  name: string;
  logo: string | null | undefined;
  lines: Array<string | null | undefined>;
  testId?: string;
}) {
  return (
    <div
      data-testid={testId}
      className="flex items-center gap-4 rounded-control bg-(--doc-brand) px-5 py-4 text-(--doc-on-brand) print:rounded-none"
    >
      {logo && (
        <div className="shrink-0 rounded-control bg-white p-1.5">
          <img src={logo} alt="" className="h-14 w-auto max-w-36 object-contain" />
        </div>
      )}
      <div className="min-w-0">
        <p className="text-xl font-extrabold">{name}</p>
        {lines
          .filter((l): l is string => Boolean(l && l.trim()))
          .slice(0, 3)
          .map((l) => (
            <p key={l} className="text-sm break-words">
              {l}
            </p>
          ))}
      </div>
    </div>
  );
}
