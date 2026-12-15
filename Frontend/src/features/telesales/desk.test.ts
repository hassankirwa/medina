import { describe, expect, it } from "vitest";
import type { Callback } from "./api";
import { deskRows, deskState } from "./desk";

const NOW = new Date(2026, 11, 15, 11, 0); // 15 Dec 2026, 11:00 local
const at = (day: number, h: number, m = 0) => new Date(2026, 11, day, h, m).toISOString();

const cb = (id: string, due: string, patch: Partial<Callback> = {}): Callback =>
  ({
    id,
    site_id: "s",
    customer_id: `c-${id}`,
    customer_code: `CUS-${id}`,
    customer_name: `Customer ${id}`,
    purpose: "sales",
    assignee_id: "a1",
    assignee_name: "Amina Yusuf",
    due_at: due,
    reason: `Reason ${id}`,
    status: "open",
    version: 1,
    ...patch,
  }) as Callback;

const LIST = [
  cb("late", at(14, 16)),
  cb("now", at(15, 11, 5)),
  cb("later", at(15, 16, 30)),
  cb("tomorrow", at(16, 9, 30)),
  cb("nextweek", at(23, 9)),
  cb("done", at(15, 12), { status: "completed" }),
];

describe("the call desk's callbacks", () => {
  it("labels overdue, due now (pending) and scheduled", () => {
    expect(deskState(cb("x", at(15, 10)), NOW)).toBe("overdue");
    expect(deskState(cb("x", at(15, 11, 10)), NOW)).toBe("due");
    expect(deskState(cb("x", at(15, 14)), NOW)).toBe("scheduled");
    expect(deskState(cb("x", at(15, 9), { status: "in_progress" }), NOW)).toBe("in_progress");
  });

  it("today keeps overdue ones; tomorrow and this week filter by day", () => {
    const ids = (day: "today" | "tomorrow" | "week") =>
      deskRows(LIST, { day, kind: "all" }, NOW).map((r) => r.callback.id);
    expect(ids("today")).toEqual(["late", "now", "later"]);
    expect(ids("tomorrow")).toEqual(["tomorrow"]);
    expect(ids("week")).toEqual(["late", "now", "later", "tomorrow"]);
  });

  it("the type filter splits pending from scheduled, and search matches text or customers", () => {
    expect(
      deskRows(LIST, { day: "today", kind: "pending" }, NOW).map((r) => r.callback.id),
    ).toEqual(["late", "now"]);
    expect(
      deskRows(LIST, { day: "today", kind: "scheduled" }, NOW).map((r) => r.callback.id),
    ).toEqual(["later"]);
    expect(
      deskRows(LIST, { day: "week", kind: "all", q: "reason tom" }, NOW).map((r) => r.callback.id),
    ).toEqual(["tomorrow"]);
    expect(
      deskRows(LIST, { day: "today", kind: "all", q: "0712", customerIds: ["c-later"] }, NOW).map(
        (r) => r.callback.id,
      ),
    ).toEqual(["later"]);
  });

  it("shows the time today, and the weekday on another day", () => {
    const rows = deskRows(LIST, { day: "week", kind: "all" }, NOW);
    expect(rows.find((r) => r.callback.id === "later")?.time).toBe("16:30");
    expect(rows.find((r) => r.callback.id === "tomorrow")?.time).toBe("Wed 09:30");
  });
});
