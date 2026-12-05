import type { ReactNode } from "react";

/*
 * The red detail each module icon carries in the design (the mic tip, the pill's
 * seam, the tag's hole...). Each one redraws a part of the Lucide icon in the
 * 24-unit icon grid, passed as children so it sits on top of the white line.
 */

const S = { stroke: "var(--color-accent-bright)" };
const F = { fill: "var(--color-accent-bright)", stroke: "none" };

export const moduleAccents: Record<string, ReactNode> = {
  "my-tasks": <path {...S} d="m9 14 2 2 4-4" />,
  telesales: <circle {...F} cx="12" cy="22" r="1.6" />,
  "sales-orders": <path {...S} d="M16 10a4 4 0 0 1-8 0" />,
  customers: <path {...S} d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2" />,
  products: <path {...S} d="m8.5 8.5 7 7" />,
  pricing: <circle {...F} cx="7.5" cy="7.5" r="1.6" />,
  inventory: (
    <>
      <circle {...F} cx="9.6" cy="9.2" r="1" />
      <circle {...F} cx="4.6" cy="17.4" r="1" />
      <circle {...F} cx="14.6" cy="17.4" r="1" />
    </>
  ),
  warehouse: <path {...S} d="M6 13h12M6 17h12" />,
  quality: <path {...S} d="m9 12 2 2 4-4" />,
  procurement: <path {...S} strokeWidth="2.6" d="M8 11h.01M8 16h.01" />,
  suppliers: <path {...S} d="m11 17 2 2a1 1 0 1 0 3-3" />,
  planning: <path {...S} d="M7 16c.5-2 1.5-7 4-7 2 0 2 3 4 3 2.5 0 4.5-5 5-7" />,
  "branch-transfers": <path {...S} d="M8 3 4 7l4 4M4 7h16" />,
  dispatch: (
    <>
      <circle {...S} cx="17" cy="18" r="2" />
      <circle {...S} cx="7" cy="18" r="2" />
    </>
  ),
  accounts: <path {...S} d="M8 6h8" />,
  payments: <path {...S} d="M6 14h2" />,
  reports: <path {...S} d="M18 17V9" />,
  "user-admin": <circle {...S} cx="18" cy="15" r="3" />,
  audit: <path {...S} d="M15 12h-5M15 8h-5" />,
  settings: <circle {...S} cx="12" cy="12" r="3" />,
};
