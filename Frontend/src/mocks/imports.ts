//! Mock catalogue import for mock mode and tests. Synthetic only. It follows the
//! API's rules the screens rely on: one run per file, rows need an approved
//! dosage-form mapping, the proposer never approves their own mapping, drafting
//! happens once, and background steps finish on the next poll.

import { http, HttpResponse } from "msw";
import type { Schemas } from "../api/client";
import { personas } from "./personas";

type Run = Schemas["ImportRunDto"];
type Mapping = Schemas["FormMappingDto"];
type Step = Schemas["ImportStepDto"];

interface RunState {
  run: Run;
  rows: string[][];
  parsed: Array<{ reasons: string[] }> | null;
}

let runs: RunState[] = [];
let mappings: Mapping[] = [];
let steps: Step[] = [];
let seq = 0;
const id = () => `20000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;
const key = (w: string) =>
  w
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();

export function resetImports(): void {
  runs = [];
  steps = [];
  seq = 0;
  const t = "2026-11-20T08:00:00Z";
  mappings = [
    {
      id: id(),
      wording: "Tablet",
      wording_key: "tablet",
      outcome: "medicine",
      dosage_form: "tablet",
      route: "oral",
      release_type: "immediate",
      status: "approved",
      version: 2,
      created_by: "00000000-0000-4000-8000-0000000000a8",
      created_at: t,
      approved_by: "00000000-0000-4000-8000-0000000000ac",
      approved_at: t,
    },
  ];
}
resetImports();

function who(request: Request) {
  const pid = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === pid);
  return p && !("error" in p.me) ? p.me : null;
}

function err(status: number, code: string, message: string) {
  return HttpResponse.json(
    { code, message, request_id: "mock-import", details: { fields: [] } },
    { status },
  );
}

function parseCsv(text: string): string[][] {
  return text
    .split(/\r?\n/)
    .filter((l) => l.trim() !== "")
    .map((l) => l.split(",").map((c) => c.trim()));
}

/** A few of the template's own forms, which the API knows without a mapping. */
const TEMPLATE_FORMS: Record<string, "medicine" | "other" | "review"> = {
  tablet: "medicine",
  capsule: "medicine",
  syrup: "medicine",
  gel: "medicine",
  "not a medicine": "other",
  powder: "review",
};

/** Where the dosage form and the strength are in a row of each kind. */
function columnsOf(run: Run) {
  return run.kind === "product_template" ? { form: 4, strength: 3 } : { form: 4, strength: 2 };
}

/** Reasons per row, from its code (template only), dosage form and strength. */
function parse(state: RunState) {
  const approved = new Map(
    mappings.filter((m) => m.status === "approved").map((m) => [m.wording_key, m]),
  );
  const at = columnsOf(state.run);
  state.parsed = state.rows.map((cells) => {
    const reasons: string[] = [];
    if (state.run.kind === "product_template" && /^example[ \d]*$/i.test(cells[0] ?? ""))
      return { reasons: ["example_row"] };
    const form = key(cells[at.form] ?? "");
    const outcome =
      approved.get(form)?.outcome ??
      (state.run.kind === "product_template" ? TEMPLATE_FORMS[form] : undefined);
    if (!outcome) reasons.push("form_unmapped");
    else if (outcome === "review") reasons.push("form_needs_review");
    if (!cells[at.strength] && outcome !== "other") reasons.push("strength_missing");
    return { reasons };
  });
  const reasons: Record<string, number> = {};
  for (const r of state.parsed)
    for (const code of r.reasons) reasons[code] = (reasons[code] ?? 0) + 1;
  const unmapped = new Map<string, number>();
  state.rows.forEach((cells, i) => {
    if (state.parsed![i]!.reasons.includes("form_unmapped"))
      unmapped.set(cells[at.form] ?? "", (unmapped.get(cells[at.form] ?? "") ?? 0) + 1);
  });
  state.run = {
    ...state.run,
    status: "parsed",
    version: state.run.version + 1,
    parse_summary: {
      candidates: state.parsed.filter((r) => r.reasons.length === 0).length,
      in_review: state.parsed.filter((r) => r.reasons.length > 0).length,
      reasons,
      unmapped_forms: [...unmapped].map(([wording, rows]) => ({ wording, rows })),
    },
  };
}

function find(runId: unknown) {
  return runs.find((r) => r.run.id === runId);
}

function queue(runId: string, kind: Step["step"], userId: string): Step {
  const s: Step = {
    id: id(),
    run_id: runId,
    step: kind,
    status: "queued",
    requested_by: userId,
    requested_at: new Date().toISOString(),
  };
  steps.unshift(s);
  return s;
}

/** The last cell names the supplier; one called "Unknown…" is not in Medina. */
function linkSuppliers(state: RunState): NonNullable<Step["link_summary"]> {
  const ready = state.rows
    .map((cells, i) => ({ cells, row_number: i + 1 }))
    .filter((_, i) => state.parsed?.[i]?.reasons.length === 0);
  const supplier = (r: { cells: string[] }) => r.cells[9] ?? "";
  const missing = ready.filter((r) => supplier(r).startsWith("Unknown"));
  const without = ready.filter((r) => !supplier(r)).length;
  return {
    linked: ready.length - missing.length - without,
    already: 0,
    without_supplier: without,
    not_linked: missing.map((r) => ({
      row_number: r.row_number,
      line: r.row_number + 1,
      code: r.cells[0] ?? "",
      supplier: supplier(r),
      reason: "SUPPLIER_NOT_FOUND",
      message: "no supplier has this name; add it, or load the supplier list first",
    })),
  };
}

function mayLink(userId: string): boolean {
  return personas.some(
    (p) =>
      !("error" in p.me) &&
      p.me.user_id === userId &&
      ["imports.stage", "procurement.supplier.manage"].every((perm) =>
        (p.me as Schemas["MeResponse"]).organization_permissions.includes(perm),
      ),
  );
}

/** What follows a finished step of a template by itself, as the API does. */
function queueNext(state: RunState, done: Step) {
  if (state.run.kind !== "product_template") return;
  const made = (counts: Record<string, number> | undefined) => Object.keys(counts ?? {}).length > 0;
  if (done.step === "draft" && made(done.draft_summary?.created))
    queue(state.run.id, "submit", done.requested_by);
  if (done.step === "approve" && made(done.batch?.reviewed)) {
    const drafter = steps.find((s) => s.run_id === state.run.id && s.step === "draft");
    const linker = [drafter?.requested_by, done.requested_by].find((u) => u && mayLink(u));
    if (linker) queue(state.run.id, "link", linker);
  }
}

/** Background steps finish the next time anyone looks. */
function finishQueued(state: RunState) {
  for (const s of steps.filter((x) => x.run_id === state.run.id && x.status === "queued")) {
    s.status = "done";
    s.finished_at = new Date().toISOString();
    const ready = state.run.parse_summary?.candidates ?? 0;
    const template = state.run.kind === "product_template";
    const created: Record<string, number> = {
      product: ready,
      formulation: ready,
      ingredient: 1,
      ...(template ? { brand: ready, sku: ready, sku_uom: ready } : {}),
    };
    if (s.step === "draft") {
      s.draft_summary = {
        drafted: ready,
        linked: 0,
        in_review: state.run.parse_summary?.in_review ?? 0,
        created,
      };
      state.run = {
        ...state.run,
        status: "drafted",
        version: state.run.version + 1,
        draft_summary: s.draft_summary,
      };
    } else if (s.step === "link") {
      s.link_summary = linkSuppliers(state);
    } else {
      const self = s.step === "approve" && s.requested_by === state.run.created_by;
      s.batch = {
        run_id: state.run.id,
        action: s.step,
        reviewed: self ? {} : created,
        already: 0,
        left_out: self
          ? [
              {
                entity: "product",
                record_id: id(),
                code: "SELF_APPROVAL",
                message: "the maker cannot approve",
              },
            ]
          : [],
      };
    }
    queueNext(state, s);
  }
}

export const importHandlers = [
  http.get("*/api/v1/imports/form-mappings", ({ request }) => {
    const status = new URL(request.url).searchParams.get("status");
    return HttpResponse.json({
      items: mappings.filter((m) => !status || m.status === status),
      next_cursor: null,
    });
  }),

  http.post("*/api/v1/imports/form-mappings", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const body = (await request.json()) as Schemas["FormMappingRequest"];
    if (mappings.some((m) => m.wording_key === key(body.wording) && m.status !== "retired"))
      return err(409, "DUPLICATE_CODE", "that wording already has a mapping");
    const m: Mapping = {
      id: id(),
      wording: body.wording,
      wording_key: key(body.wording),
      outcome: body.outcome,
      dosage_form: body.dosage_form ?? null,
      route: body.route ?? null,
      release_type: body.release_type ?? null,
      status: "proposed",
      version: 1,
      created_by: me.user_id,
      created_at: new Date().toISOString(),
    };
    mappings.push(m);
    return HttpResponse.json(m, { status: 201 });
  }),

  http.post("*/api/v1/imports/form-mappings/:mappingId/:step", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const i = mappings.findIndex((m) => m.id === params.mappingId);
    const m = mappings[i];
    if (!m) return err(404, "NOT_FOUND", "no such mapping");
    if (params.step === "approve" && m.created_by === me.user_id)
      return err(403, "SELF_APPROVAL", "the proposer cannot approve");
    const next: Mapping = {
      ...m,
      status: params.step === "approve" ? "approved" : "retired",
      version: m.version + 1,
      ...(params.step === "approve"
        ? { approved_by: me.user_id, approved_at: new Date().toISOString() }
        : {}),
    };
    mappings[i] = next;
    return HttpResponse.json(next);
  }),

  http.get(
    "*/api/v1/imports/product-template",
    () =>
      new HttpResponse("mock workbook", {
        headers: {
          "Content-Type": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
          "Content-Disposition": 'attachment; filename="medina_products_template.xlsx"',
        },
      }),
  ),

  http.get("*/api/v1/imports", () =>
    HttpResponse.json({ items: [...runs].reverse().map((r) => r.run), next_cursor: null }),
  ),

  http.post("*/api/v1/imports", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const url = new URL(request.url);
    const text = await request.text();
    const lines = parseCsv(text);
    const existing = runs.find((r) => r.run.sha256 === `mock-${text.length}-${lines.length}`);
    if (existing) return HttpResponse.json(existing.run, { status: 200 });
    const state: RunState = {
      run: {
        id: id(),
        kind: (url.searchParams.get("kind") ?? "catalogue_list") as Run["kind"],
        file_name: url.searchParams.get("file_name") ?? "file.csv",
        sha256: `mock-${text.length}-${lines.length}`,
        size_bytes: text.length,
        header: lines[0] ?? [],
        row_count: Math.max(lines.length - 1, 0),
        status: "staged",
        version: 1,
        created_by: me.user_id,
        created_at: new Date().toISOString(),
      },
      rows: lines.slice(1),
      parsed: null,
    };
    runs.push(state);
    if (state.run.kind === "product_template") parse(state);
    return HttpResponse.json(state.run, { status: 201 });
  }),

  http.get("*/api/v1/imports/:runId", ({ params }) => {
    const state = find(params.runId);
    if (!state) return err(404, "NOT_FOUND", "no such run");
    finishQueued(state);
    return HttpResponse.json(state.run);
  }),

  http.get("*/api/v1/imports/:runId/rows", ({ params, request }) => {
    const state = find(params.runId);
    if (!state) return err(404, "NOT_FOUND", "no such run");
    const reason = new URL(request.url).searchParams.get("reason");
    const items = state.rows
      .map((cells, i) => ({
        row_number: i + 1,
        line: i + 2,
        cells,
        parsed: state.parsed != null,
        reasons: state.parsed?.[i]?.reasons ?? [],
      }))
      .filter((r) => !reason || r.reasons.includes(reason));
    return HttpResponse.json({ items, next_after: null });
  }),

  http.get("*/api/v1/imports/:runId/steps", ({ params }) => {
    const state = find(params.runId);
    if (!state) return err(404, "NOT_FOUND", "no such run");
    finishQueued(state);
    return HttpResponse.json({
      items: steps.filter((s) => s.run_id === params.runId),
      next_cursor: null,
    });
  }),

  http.post("*/api/v1/imports/:runId/:step", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const state = find(params.runId);
    if (!state) return err(404, "NOT_FOUND", "no such run");
    switch (params.step) {
      case "parse":
        if (state.run.status === "drafted")
          return err(409, "INVALID_STATE", "drafted runs are not read again");
        parse(state);
        return HttpResponse.json(state.run);
      case "draft":
        if (state.run.status !== "parsed") return err(409, "INVALID_STATE", "read the run first");
        return HttpResponse.json(queue(state.run.id, "draft", me.user_id), { status: 202 });
      case "link":
      case "submit":
      case "approve":
        if (params.step === "link" && state.run.kind !== "product_template")
          return err(409, "INVALID_STATE", "only a product template names suppliers to link");
        if (state.run.status !== "drafted") return err(409, "INVALID_STATE", "make drafts first");
        return HttpResponse.json(queue(state.run.id, params.step, me.user_id), { status: 202 });
    }
    return err(404, "NOT_FOUND", "unknown step");
  }),
];
