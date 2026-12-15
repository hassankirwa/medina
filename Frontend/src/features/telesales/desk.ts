//! The call desk's callbacks table (design U1): which day and type filters keep a callback, its
//! status chip (overdue, pending = due now, scheduled, in progress) and its time. Pure, so it is
//! unit-tested.

import type { Callback } from "./api";
import { formatTime } from "./telesales";

export type DeskDay = "today" | "tomorrow" | "week";
export type DeskKind = "all" | "pending" | "scheduled";
export type DeskState = "overdue" | "due" | "scheduled" | "in_progress";

export interface DeskRow {
  callback: Callback;
  state: DeskState;
  /** "09:30" today, "Tue 09:30" another day. */
  time: string;
}

/** Within 15 minutes either side is "due now", as the desk's buckets count it. */
const WINDOW = 15 * 60_000;

export function deskState(
  c: Pick<Callback, "status" | "due_at">,
  now: Date = new Date(),
): DeskState {
  if (c.status === "in_progress") return "in_progress";
  const due = Date.parse(c.due_at);
  if (due < now.getTime() - WINDOW) return "overdue";
  if (due <= now.getTime() + WINDOW) return "due";
  return "scheduled";
}

const startOfDay = (d: Date, plusDays = 0) => {
  const x = new Date(d);
  x.setHours(0, 0, 0, 0);
  x.setDate(x.getDate() + plusDays);
  return x.getTime();
};

export function deskRows(
  callbacks: Callback[],
  f: { q?: string; day: DeskDay; kind: DeskKind; customerIds?: string[] },
  now: Date = new Date(),
): DeskRow[] {
  const q = f.q?.trim().toLowerCase() ?? "";
  const today = startOfDay(now);
  const tomorrow = startOfDay(now, 1);
  const after = startOfDay(now, 2);
  const week = startOfDay(now, 7);
  return callbacks
    .filter((c) => c.status === "open" || c.status === "in_progress")
    .map((c) => ({ c, due: Date.parse(c.due_at), state: deskState(c, now) }))
    .filter(({ due, state }) => {
      // Overdue ones stay on today's and this week's list until they are done.
      const late = state === "overdue" || state === "in_progress";
      if (f.day === "today") return due < tomorrow || late;
      if (f.day === "tomorrow") return due >= tomorrow && due < after;
      return due < week || late;
    })
    .filter(({ state }) =>
      f.kind === "pending"
        ? state !== "scheduled"
        : f.kind === "scheduled"
          ? state === "scheduled"
          : true,
    )
    .filter(
      ({ c }) =>
        !q ||
        [c.customer_name, c.customer_code, c.reason].some((v) => v.toLowerCase().includes(q)) ||
        !!f.customerIds?.includes(c.customer_id),
    )
    .sort((a, b) => a.due - b.due)
    .map(({ c, due, state }) => ({
      callback: c,
      state,
      time:
        due >= today && due < tomorrow
          ? formatTime(c.due_at)
          : `${new Date(due).toLocaleDateString("en-GB", { weekday: "short" })} ${formatTime(c.due_at)}`,
    }));
}
