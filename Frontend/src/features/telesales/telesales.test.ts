import { describe, expect, it } from "vitest";
import type { Me } from "../../api/client";
import type { CallRecord } from "./api";
import {
  callsToday,
  checkCallback,
  defaultCallback,
  dueAt,
  elapsed,
  filterCalls,
  formatDuration,
  historySearch,
  telesalesAccess,
} from "./telesales";

const branch = (id: string, name: string) => ({
  id,
  code: id.toUpperCase(),
  name,
  kind: "branch",
  timezone: "Africa/Nairobi",
  active: true,
  version: 1,
  created_at: "",
  updated_at: "",
});

const me = (perms: Array<[string, string[]]>, working: string | null = null) =>
  ({
    user_id: "u",
    organization_permissions: [],
    working_branch_id: working,
    branches: perms.map(([id, permissions]) => ({ branch: branch(id, id), permissions })),
  }) as unknown as Me;

const call = (o: Partial<CallRecord>): CallRecord =>
  ({
    id: "c",
    reference: "CALL-00001",
    customer_name: "Coast Care Pharmacy",
    customer_code: "CUS-00118",
    phone: "0700 111 222",
    direction: "inbound",
    outcome: "order_taken",
    started_at: "2026-12-08T09:00:00Z",
    ...o,
  }) as CallRecord;

describe("telesales", () => {
  it("lists the sites where the user works calls, working branch first", () => {
    const m = me(
      [
        ["main", ["sales.callback.manage"]],
        ["mombasa", ["sales.callback.manage"]],
        ["kisumu", ["customers.read"]],
      ],
      "mombasa",
    );
    expect(telesalesAccess(m).sites.map((s) => s.id)).toEqual(["mombasa", "main"]);
    expect(telesalesAccess(me([["main", ["sales.order.create"]]])).any).toBe(false);
  });

  it("formats durations and counts elapsed time", () => {
    expect(formatDuration(245)).toBe("04:05");
    expect(formatDuration(3725)).toBe("1:02:05");
    expect(formatDuration(null)).toBe("—");
    expect(elapsed("2026-12-08T09:00:00Z", new Date("2026-12-08T09:03:24Z"))).toBe(204);
    expect(elapsed("2026-12-08T09:00:00Z", new Date("2026-12-08T08:00:00Z"))).toBe(0);
  });

  it("reads the history filters from the URL, agent me by default", () => {
    expect(historySearch({})).toEqual({
      mine: undefined,
      direction: undefined,
      outcome: undefined,
      q: undefined,
    });
    expect(historySearch({ mine: "false", direction: "outbound", outcome: "no_answer" })).toEqual({
      mine: false,
      direction: "outbound",
      outcome: "no_answer",
      q: undefined,
    });
    expect(historySearch({ direction: "sideways", outcome: "maybe" }).direction).toBeUndefined();
  });

  it("filters calls by direction, outcome and customer or number", () => {
    const calls = [
      call({ id: "1" }),
      call({ id: "2", direction: "outbound", outcome: "no_answer", customer_name: "Uhuru Clinic" }),
    ];
    expect(filterCalls(calls, { direction: "outbound" }).map((c) => c.id)).toEqual(["2"]);
    expect(filterCalls(calls, { q: "uhuru" }).map((c) => c.id)).toEqual(["2"]);
    expect(filterCalls(calls, { q: "0700111" }).map((c) => c.id)).toEqual(["1", "2"]);
    expect(filterCalls(calls, { outcome: "order_taken" }).map((c) => c.id)).toEqual(["1"]);
  });

  it("checks a callback form", () => {
    const now = new Date("2026-12-08T09:00:00");
    expect(dueAt("2026-12-09", "25:00")).toBeNull();
    expect(checkCallback({ date: "", time: "", reason: "", assignee_id: "" }, now)).toEqual({
      date: "Choose a date and time.",
      reason: "Say why to call back.",
    });
    expect(
      checkCallback({ date: "2026-12-07", time: "10:00", reason: "x", assignee_id: "" }, now).date,
    ).toBe("Choose a time ahead.");
    expect(
      checkCallback(
        { date: "2026-12-09", time: "10:00", reason: "Price list", assignee_id: "" },
        now,
      ),
    ).toEqual({});
    expect(defaultCallback(now)).toEqual({ date: "2026-12-09", time: "10:00" });
  });

  it("counts today's calls", () => {
    const now = new Date("2026-12-08T15:00:00");
    const calls = [
      call({ started_at: new Date("2026-12-08T09:00:00").toISOString() }),
      call({ started_at: new Date("2026-12-07T09:00:00").toISOString() }),
    ];
    expect(callsToday(calls, now)).toBe(1);
  });
});
