//! Mock `GET /my-tasks` (plan `sales-customers` phase 4; design X1), derived from the other
//! mock stores so an approval anywhere moves its task to "Done by me" within the session.
//! Like the API: a task is listed when the caller holds the deciding permission where it is
//! decided (organization, or the supplying/receiving site); their own are marked
//! `self_created`; waiting is oldest first, done newest decision first, 90 days back.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { catalogueTaskSources } from "./catalogue";
import { creditTaskSources } from "./customers";
import { billTaskSources } from "./financeBills";
import { creditNoteTaskSources } from "./financeCreditNotes";
import { adjustmentTaskSources } from "./financeMonthEnd";
import { runTaskSources } from "./financeRuns";
import { personas } from "./personas";
import { priceTaskSources } from "./pricing";
import { procurementTaskSources } from "./procurement";
import { salesOrderTaskSources } from "./salesOrders";
import { countTaskSources } from "./stockCounts";
import type { TaskSource } from "./taskSource";
import { transferTaskSources } from "./transfers";
import { warehouseTaskSources } from "./warehouse";

type Task = Schemas["TaskDto"];

const DONE_DAYS = 90;

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function mayDecide(me: Me, s: TaskSource): boolean {
  if (s.checkedAt === null) return me.organization_permissions.includes(s.permission);
  const at = (permission: string) =>
    me.branches.some((b) => b.branch.id === s.checkedAt && b.permissions.includes(permission));
  // The packing check: a head of branch, or warehouse staff who did not pick the order.
  if (s.task.type === "order_pack")
    return (
      at("sales.order.approve_exception") || (at(s.permission) && !s.makers.includes(me.user_id))
    );
  return at(s.permission);
}

function key(t: TaskSource["task"], decision: TaskSource["decision"]): string {
  const line = t.line_no == null ? "" : `:${t.line_no}`;
  const outcome = t.type === "quality_release" && decision ? `:${decision}` : "";
  return `${t.type}:${t.document_id}${line}${outcome}`;
}

function sources(): TaskSource[] {
  return [
    ...priceTaskSources(),
    ...creditTaskSources(),
    ...transferTaskSources(),
    ...procurementTaskSources(),
    ...catalogueTaskSources(),
    ...salesOrderTaskSources(),
    ...warehouseTaskSources(),
    ...billTaskSources(),
    ...runTaskSources(),
    ...adjustmentTaskSources(),
    ...creditNoteTaskSources(),
    ...countTaskSources(),
  ];
}

function err(status: number, code: string, message: string, field?: string) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: "mock-tasks",
      details: field ? { fields: [{ field, message }] } : {},
    },
    { status },
  );
}

export const taskHandlers = [
  http.get("*/api/v1/my-tasks", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const url = new URL(request.url);
    const view = url.searchParams.get("view") ?? "waiting";
    const type = url.searchParams.get("type");
    const branch = url.searchParams.get("branch_id");
    const after = url.searchParams.get("after");
    const limit = Number(url.searchParams.get("limit") ?? 50);
    if (!Number.isInteger(limit) || limit < 1 || limit > 200)
      return err(422, "VALIDATION_FAILED", "must be between 1 and 200", "limit");

    const since = Date.now() - DONE_DAYS * 86_400_000;
    let items: Task[] = sources()
      .filter((s) => !type || s.task.type === type)
      .filter((s) =>
        view === "done"
          ? s.decidedBy === me.user_id && !!s.decidedAt && Date.parse(s.decidedAt) >= since
          : s.waiting && mayDecide(me, s),
      )
      .map((s): Task => ({
        ...s.task,
        key: key(s.task, view === "done" ? s.decision : null),
        self_created:
          view !== "done" && s.task.type !== "order_pack" && s.makers.includes(me.user_id),
        decision: view === "done" ? s.decision : null,
        decided_at: view === "done" ? s.decidedAt : null,
      }))
      .filter((t) => !branch || t.branch?.id === branch);
    items =
      view === "done"
        ? items.sort(
            (a, b) =>
              (b.decided_at ?? "").localeCompare(a.decided_at ?? "") || b.key.localeCompare(a.key),
          )
        : items.sort(
            (a, b) => a.requested_at.localeCompare(b.requested_at) || a.key.localeCompare(b.key),
          );
    const total = items.length;
    let start = 0;
    if (after) {
      const at = items.findIndex((t) => t.key === after);
      if (at < 0) return err(422, "VALIDATION_FAILED", "is not a task of this list", "after");
      start = at + 1;
    }
    const page = items.slice(start, start + limit);
    return HttpResponse.json({
      items: page,
      next_cursor: start + limit < total ? (page[page.length - 1]?.key ?? null) : null,
      total,
    } satisfies Schemas["TaskPageDto"]);
  }),
];
