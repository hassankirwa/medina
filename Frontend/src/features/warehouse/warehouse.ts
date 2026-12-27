//! Warehouse and dispatch rules the screens share (plan `sales-delivery`): who may pick, pack,
//! plan runs and hand over at which site, the labels of the stages, short reasons, stop outcomes
//! and failure reasons, the URL filters, and the small sums the screens show.

import type { Me } from "../../api/client";
import type {
  FailureReason,
  PickLine,
  RunStatus,
  ShortReason,
  StopStatus,
  WarehouseLine,
} from "./api";

const can = (me: Me, site: string, perm: string) =>
  me.branches.some((b) => b.branch.id === site && b.branch.active && b.permissions.includes(perm));

const sitesWith = (me: Me, perms: string[]) =>
  me.branches
    .filter((b) => b.branch.active && perms.some((p) => b.permissions.includes(p)))
    .map((b) => b.branch)
    // The working branch first.
    .sort((a, b) => Number(b.id === me.working_branch_id) - Number(a.id === me.working_branch_id))
    .map((b) => ({ id: b.id, name: b.name }));

export interface WarehouseAccess {
  /**
   * Sites whose warehouse the user works: picking, packing or dispatch. A head of branch
   * checks the packing without picking (G4), as the API allows.
   */
  sites: Array<{ id: string; name: string }>;
  /** Sites whose runs the user plans and records. */
  dispatchSites: Array<{ id: string; name: string }>;
  pick: (site: string) => boolean;
  dispatch: (site: string) => boolean;
  handOver: (site: string) => boolean;
  /** A head of branch may pack their own pick, with a reason (one-person branch, G4). */
  override: (site: string) => boolean;
}

export function warehouseAccess(me: Me): WarehouseAccess {
  return {
    sites: sitesWith(me, [
      "inventory.pick",
      "inventory.dispatch.post",
      "sales.order.approve_exception",
    ]),
    dispatchSites: sitesWith(me, ["inventory.dispatch.post"]),
    pick: (s) => can(me, s, "inventory.pick"),
    dispatch: (s) => can(me, s, "inventory.dispatch.post"),
    handOver: (s) => can(me, s, "inventory.issue.post"),
    override: (s) => can(me, s, "sales.order.approve_exception"),
  };
}

// ------------------------------------------------------------------- labels

export const SHORT_REASONS: ShortReason[] = [
  "not_found",
  "damaged",
  "expired",
  "count_short",
  "other",
];
export const SHORT_REASON_LABEL: Record<ShortReason, string> = {
  not_found: "Not found at the location",
  damaged: "Damaged",
  expired: "Expired",
  count_short: "Fewer on the shelf than recorded",
  other: "Other",
};

export const RUN_STATUS_LABEL: Record<RunStatus, string> = {
  planned: "Planned",
  dispatched: "On the road",
  completed: "Completed",
  cancelled: "Cancelled",
};
export const RUN_STATUS_TONE: Record<RunStatus, string> = {
  planned: "bg-line/60 text-ink-muted",
  dispatched: "bg-info-50 text-brand-700",
  completed: "bg-success-50 text-success",
  cancelled: "bg-line/60 text-ink-subtle",
};

export const STOP_STATUS_LABEL: Record<StopStatus, string> = {
  pending: "No outcome yet",
  delivered: "Delivered",
  partly_delivered: "Partly delivered",
  failed: "Not delivered",
};
export const STOP_STATUS_TONE: Record<StopStatus, string> = {
  pending: "bg-line/60 text-ink-muted",
  delivered: "bg-success-50 text-success",
  partly_delivered: "bg-warning-50 text-warning",
  failed: "bg-danger-50 text-danger",
};

export const FAILURE_REASONS: FailureReason[] = ["closed", "refused", "wrong_address", "other"];
export const FAILURE_REASON_LABEL: Record<FailureReason, string> = {
  closed: "Customer closed",
  refused: "Refused the delivery",
  wrong_address: "Wrong address",
  other: "Other",
};

/** "PL-00012", "DR-00007", "SO-00031". */
export const pad5 = (n: number) => String(n).padStart(5, "0");
export const runReference = (n: number) => `DR-${pad5(n)}`;
export const orderReference = (n: number) => `SO-${pad5(n)}`;

export const WAREHOUSE_ERROR: Record<string, string> = {
  VERSION_CONFLICT: "Someone changed this first. Reload to see their changes.",
  STOCK_RESERVED: "That batch is held for another order. Pick from another batch.",
  BATCH_EXPIRED: "That batch has expired. Pick an unexpired batch.",
  INSUFFICIENT_STOCK: "There is not that much of the batch at that location.",
  FOUR_EYES: "You picked this order: another person checks the packing.",
  SAME_PERSON: "You picked this order: another person checks the packing.",
  INVALID_STATE: "This can't be done in the order's or run's current state.",
  FORBIDDEN: "You don't have permission to do this at this branch.",
  PAYLOAD_TOO_LARGE: "The file is over 5 MB.",
  UNSUPPORTED_MEDIA_TYPE: "Keep a PDF or a JPEG photo of the signed note.",
  NOT_PAID:
    "This customer pays before the goods are handed over. Enter what the driver collected, or ask the head of branch to deliver on credit.",
};

// ------------------------------------------------------------------- sums

/** Units of a pick line still to pick. */
export const toPick = (l: PickLine) => l.quantity - l.picked_quantity - l.short_quantity;

/** "AMX-2406 · exp 30 Jun 2027 · A-01-02". */
export function batchLabel(b: { lot_number: string; location_code: string }, expiry: string) {
  return `${b.lot_number} · exp ${expiry} · ${b.location_code}`;
}

/** Units of a warehouse line waiting for the packing check. */
export const toPack = (l: WarehouseLine) => l.staged;

// ------------------------------------------------------------------- URL filters

export interface BoardSearch {
  site?: string;
  date?: string;
}
export interface DispatchSearch {
  site?: string;
  status?: RunStatus;
}

const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;
const str = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim() : undefined);

export function boardSearch(s: Record<string, unknown>): BoardSearch {
  const date = str(s.date);
  return { site: str(s.site), date: date && DATE_RE.test(date) ? date : undefined };
}

export function dispatchSearch(s: Record<string, unknown>): DispatchSearch {
  const status = str(s.status);
  return {
    site: str(s.site),
    status:
      status === "planned" || status === "dispatched" || status === "completed"
        ? status
        : undefined,
  };
}

/** The site a screen works on: the one in the URL when the user works there, else the first. */
export function pickSite(
  sites: Array<{ id: string; name: string }>,
  wanted: string | undefined,
): { id: string; name: string } | undefined {
  return sites.find((s) => s.id === wanted) ?? sites[0];
}

/** Today's date (YYYY-MM-DD) where the site is, not in UTC: Medina's sites keep Nairobi time. */
export function siteToday(timeZone = "Africa/Nairobi", now: Date = new Date()): string {
  return new Intl.DateTimeFormat("en-CA", {
    timeZone,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  }).format(now);
}

export interface NoteBatch {
  batch_id: string;
  lot_number: string;
  expires_on: string;
}
export interface NoteLine {
  line: WarehouseLine;
  quantity: number;
  batches: NoteBatch[];
}

/**
 * What one delivery note covers. While anything is packed or on the road, the note is for that
 * shipment only (earlier deliveries are not counted again); once everything is out, a reprint
 * shows what was delivered. A batch picked from two shelves is one row.
 */
export function shipmentLines(lines: WarehouseLine[]): NoteLine[] {
  const going = (l: WarehouseLine) => l.packed + l.in_transit;
  const out = lines.some((l) => going(l) > 0);
  return lines
    .map((l) => {
      const batches = new Map<string, NoteBatch>();
      for (const b of l.batches) {
        const here = out ? b.packed + b.in_transit : b.delivered;
        if (here > 0 && !batches.has(b.batch_id))
          batches.set(b.batch_id, {
            batch_id: b.batch_id,
            lot_number: b.lot_number,
            expires_on: b.expires_on,
          });
      }
      return { line: l, quantity: out ? going(l) : l.delivered, batches: [...batches.values()] };
    })
    .filter((n) => n.quantity > 0);
}

/** A store shelf, not the system's dispatch staging (`MAIN.DISPATCH`) or transit location. */
export function isStoreShelf(locationCode: string): boolean {
  const code = locationCode.toUpperCase();
  return !code.endsWith(".DISPATCH") && !code.endsWith(".TRANSIT");
}
