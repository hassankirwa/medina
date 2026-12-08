//! Telesales words and rules the screens share (designs T1–T4): who works calls where, outcome
//! and direction labels, durations and times, the call history's URL filters, and the checks a
//! callback form runs before it is sent.

import type { Me } from "../../api/client";
import type { CallDirection, CallOutcome, CallRecord } from "./api";

export const MANAGE = "sales.callback.manage";

export interface TelesalesAccess {
  /** Sites where the user works calls and callbacks, the working branch first. */
  sites: Array<{ id: string; name: string }>;
  any: boolean;
}

export function telesalesAccess(me: Me): TelesalesAccess {
  const sites = me.branches
    .filter((b) => b.branch.active && b.permissions.includes(MANAGE))
    .map((b) => b.branch)
    .sort((a, b) => Number(b.id === me.working_branch_id) - Number(a.id === me.working_branch_id))
    .map((b) => ({ id: b.id, name: b.name }));
  return { sites, any: sites.length > 0 };
}

export const OUTCOMES: CallOutcome[] = [
  "order_taken",
  "callback_scheduled",
  "information",
  "no_answer",
  "not_interested",
  "complaint",
  "other",
];

export const OUTCOME_LABEL: Record<CallOutcome, string> = {
  order_taken: "Order taken",
  callback_scheduled: "Callback needed",
  information: "Enquiry only",
  no_answer: "No answer",
  not_interested: "Not interested",
  complaint: "Complaint",
  other: "Other",
};

export const DIRECTION_LABEL: Record<CallDirection, string> = {
  inbound: "In",
  outbound: "Out",
};

/** 245 → "04:05"; 3725 → "1:02:05". */
export function formatDuration(seconds: number | null | undefined): string {
  if (seconds == null || seconds < 0) return "—";
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = seconds % 60;
  const two = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${two(m)}:${two(s)}`;
}

/** Seconds from `startedAt` to `now`, never below 0. */
export function elapsed(startedAt: string, now: Date = new Date()): number {
  return Math.max(0, Math.floor((now.getTime() - new Date(startedAt).getTime()) / 1000));
}

/** "14:05" in the browser's time zone. */
export function formatTime(iso: string): string {
  return new Date(iso).toLocaleTimeString("en-KE", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

/** "07 Dec, 14:05". */
export function formatDayTime(iso: string): string {
  const d = new Date(iso);
  const day = d.toLocaleDateString("en-GB", { day: "2-digit", month: "short" });
  return `${day}, ${formatTime(iso)}`;
}

/** Calls started today (browser's day). */
export function callsToday(calls: CallRecord[], now: Date = new Date()): number {
  const day = now.toDateString();
  return calls.filter((c) => new Date(c.started_at).toDateString() === day).length;
}

// ------------------------------------------------------------------- call history search

export interface HistorySearch {
  mine?: boolean;
  direction?: CallDirection;
  outcome?: CallOutcome;
  q?: string;
}

const str = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim() : undefined);

export function historySearch(s: Record<string, unknown>): HistorySearch {
  const direction = str(s.direction);
  const outcome = str(s.outcome);
  return {
    // "Agent: me" is the default (T4); `mine=false` shows everyone's.
    mine: s.mine === false || s.mine === "false" ? false : undefined,
    direction: direction === "inbound" || direction === "outbound" ? direction : undefined,
    outcome: OUTCOMES.includes(outcome as CallOutcome) ? (outcome as CallOutcome) : undefined,
    q: str(s.q),
  };
}

/** The page's calls narrowed by direction, outcome and customer or number text. */
export function filterCalls(calls: CallRecord[], s: HistorySearch): CallRecord[] {
  const q = s.q?.toLowerCase();
  return calls.filter(
    (c) =>
      (!s.direction || c.direction === s.direction) &&
      (!s.outcome || c.outcome === s.outcome) &&
      (!q ||
        c.customer_name.toLowerCase().includes(q) ||
        c.customer_code.toLowerCase().includes(q) ||
        (c.phone ?? "").replace(/\s/g, "").includes(q.replace(/\s/g, ""))),
  );
}

// ------------------------------------------------------------------- callbacks list search

export interface CallbacksSearch {
  state?: "closed";
  everyone?: boolean;
}

export function callbacksSearch(s: Record<string, unknown>): CallbacksSearch {
  return {
    state: s.state === "closed" ? "closed" : undefined,
    everyone: s.everyone === true || s.everyone === "true" ? true : undefined,
  };
}

// ------------------------------------------------------------------- callback form

export interface CallbackForm {
  date: string;
  time: string;
  reason: string;
  assignee_id: string;
}

export type CallbackErrors = Partial<Record<keyof CallbackForm, string>>;

/** Local date and time to an RFC 3339 instant, or null when not a real time. */
export function dueAt(date: string, time: string): string | null {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(date) || !/^\d{2}:\d{2}$/.test(time)) return null;
  const d = new Date(`${date}T${time}`);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

export function checkCallback(f: CallbackForm, now: Date = new Date()): CallbackErrors {
  const e: CallbackErrors = {};
  const due = dueAt(f.date, f.time);
  if (!due) e.date = "Choose a date and time.";
  else if (new Date(due).getTime() < now.getTime() - 5 * 60_000) e.date = "Choose a time ahead.";
  if (!f.reason.trim()) e.reason = "Say why to call back.";
  else if (f.reason.trim().length > 500) e.reason = "500 characters at most.";
  return e;
}

/** Tomorrow at 10:00 local, the default for a new callback. */
export function defaultCallback(now: Date = new Date()): { date: string; time: string } {
  const d = new Date(now);
  d.setDate(d.getDate() + 1);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return { date: `${y}-${m}-${day}`, time: "10:00" };
}

export const CALL_ERROR: Record<string, string> = {
  CALL_IN_PROGRESS: "You are already on a call. End it before starting another.",
  VERSION_CONFLICT: "Someone changed this in the meantime. Reload and try again.",
};
