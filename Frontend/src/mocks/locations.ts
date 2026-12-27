//! Mock sites, zones and bins (warehouse plan Phase 2). Like the API: reading needs
//! warehouse.bins.manage, warehouse.labels.print or inventory.stock.read at the site;
//! generating, retiring and old codes need warehouse.bins.manage; labels need
//! warehouse.labels.print. Codes already there are kept; I and O are never used; a bin
//! holding stock cannot be retired; an old code never hides an open location.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { branches, personas } from "./personas";

type Bin = Schemas["BinDto"];
type Range = Schemas["BinRangeDto"];

const LABELS: Record<string, string> = {
  receiving: "Receiving",
  quarantine: "Quarantine",
  cold: "Cold room",
  staging: "Staging",
  hold: "On hold",
  returns: "Returns",
  blocked: "Blocked stock",
  dispatch: "Dispatch",
  bulk: "Pallet racks",
  transfer: "Transfer",
  pick: "Pick shelves",
  controlled: "Controlled drugs",
  packing: "Pack and check",
  unsorted: "Unsorted",
};

const SITES: Record<
  string,
  { kind: string; site_code: string | null; town: string | null; gln: string | null }
> = {
  [branches.main.id]: {
    kind: "main_warehouse",
    site_code: "HQ",
    town: "Nairobi",
    gln: "9521234000013",
  },
  [branches.mombasa.id]: {
    kind: "branch",
    site_code: "MSA",
    town: "Mombasa",
    gln: "9521234000181",
  },
  [branches.kisumu.id]: { kind: "branch", site_code: null, town: null, gln: null },
};

let bins: Bin[] = [];
let seq = 0;

function makeBin(branchId: string, code: string, zoneType: string, extra: Partial<Bin> = {}): Bin {
  seq += 1;
  const parts = /^([A-Z0-9]+)-([A-Z]{4})-([A-Z])(\d{2})-(\d)([A-Z])$/.exec(code);
  return {
    id: `00000000-0000-4000-8000-${String(seq).padStart(12, "0")}`,
    branch_id: branchId,
    code,
    name: parts
      ? `${LABELS[zoneType]} ${parts[3]}${parts[4]}, level ${parts[5]}, position ${parts[6]}`
      : code,
    location_type: parts ? "bin" : "warehouse",
    zone_type: zoneType,
    zone: parts ? `${parts[1]}-${parts[2]}` : code,
    hall: parts && parts[1]!.startsWith("H") ? Number(parts[1]!.slice(1)) : null,
    zone_code: parts ? parts[2]! : null,
    aisle: parts ? parts[3]! : null,
    bay: parts ? Number(parts[4]) : null,
    level: parts ? Number(parts[5]) : null,
    position: parts ? parts[6]! : null,
    pick_sequence: null,
    max_units: null,
    single_sku: false,
    active: true,
    version: 1,
    has_stock: false,
    aliases: [],
    ...extra,
  };
}

export function resetLocations(): void {
  seq = 0;
  bins = [
    makeBin(branches.main.id, "MAIN.WH", "unsorted", { has_stock: true }),
    ...["A", "B"].flatMap((a) =>
      [1, 2, 3, 4, 5].map((b) =>
        makeBin(branches.main.id, `H1-QUAR-${a}0${b}-1A`, "quarantine", {
          active: !(a === "A" && b === 5),
        }),
      ),
    ),
    makeBin(branches.main.id, "H1-QUAR-C01-1A", "quarantine"),
    makeBin(branches.mombasa.id, "MOMBASA.STORE", "unsorted", { has_stock: true }),
  ];
}
resetLocations();

/** Adds bins at a site, for the put-away mock (its reset runs after `resetLocations`). */
export function addMockBins(
  branchId: string,
  list: Array<[code: string, zoneType: string, extra?: Partial<Bin>]>,
): Bin[] {
  const made = list.map(([code, zoneType, extra]) => makeBin(branchId, code, zoneType, extra));
  bins.push(...made);
  return made;
}

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function can(me: Me, branchId: string, ...perms: string[]): boolean {
  const at = me.branches.find((b) => b.branch.id === branchId)?.permissions ?? [];
  return perms.some((p) => at.includes(p));
}

const READ = ["warehouse.bins.manage", "warehouse.labels.print", "inventory.stock.read"];

function err(status: number, code: string, message: string, fields?: unknown[]) {
  return HttpResponse.json(
    { code, message, request_id: "mock", ...(fields ? { details: { fields } } : {}) },
    { status },
  );
}

function letters(spec: string): string[] | null {
  const out = new Set<string>();
  for (const part of spec
    .split(",")
    .map((p) => p.trim())
    .filter(Boolean)) {
    const m = /^([A-Z])(?:-([A-Z]))?$/.exec(part.toUpperCase());
    if (!m) return null;
    const from = m[1]!.charCodeAt(0);
    const to = (m[2] ?? m[1]!).charCodeAt(0);
    if (from > to) return null;
    for (let c = from; c <= to; c++) {
      const l = String.fromCharCode(c);
      if (l === "I" || l === "O") {
        if (from === to) return null;
      } else out.add(l);
    }
  }
  return out.size ? [...out].sort() : null;
}

function site(branchId: string) {
  const b = Object.values(branches).find((x) => x.id === branchId);
  const s = SITES[branchId];
  if (!b || !s) return null;
  return {
    branch_id: b.id,
    branch_code: b.code,
    branch_name: b.name,
    kind: s.kind,
    site_code: s.site_code,
    town: s.town,
    gln: s.gln,
    code_prefix: s.kind === "main_warehouse" ? "H" : s.site_code,
  };
}

function pdf(name: string) {
  return new HttpResponse(new Blob(["%PDF-1.7 mock"], { type: "application/pdf" }), {
    headers: {
      "Content-Type": "application/pdf",
      "Content-Disposition": `attachment; filename="${name}.pdf"`,
    },
  });
}

export const locationHandlers = [
  http.get("*/api/v1/branches/:branch/zones", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branch = String(params.branch);
    if (!can(me, branch, ...READ)) return err(403, "FORBIDDEN", "missing permission");
    const s = site(branch);
    if (!s) return err(404, "NOT_FOUND", "branch not found");
    const groups = new Map<string, Bin[]>();
    for (const b of bins.filter((x) => x.branch_id === branch))
      groups.set(b.zone, [...(groups.get(b.zone) ?? []), b]);
    const zones = [...groups.entries()]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([zone, list]) => ({
        zone,
        zone_type: list[0]!.zone_type,
        zone_type_label: LABELS[list[0]!.zone_type] ?? list[0]!.zone_type,
        hall: list[0]!.hall,
        zone_code: list[0]!.zone_code,
        bins: list.length,
        active: list.filter((b) => b.active).length,
        with_stock: list.filter((b) => b.has_stock).length,
      }));
    return HttpResponse.json({ site: s, zones });
  }),

  http.get("*/api/v1/branches/:branch/bins", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branch = String(params.branch);
    if (!can(me, branch, ...READ)) return err(403, "FORBIDDEN", "missing permission");
    const zone = new URL(request.url).searchParams.get("zone");
    const items = bins.filter((b) => b.branch_id === branch && (!zone || b.zone === zone));
    return HttpResponse.json({ items: items.slice(0, 200), next_cursor: null });
  }),

  http.get("*/api/v1/warehouse/bin-layouts/hq", () =>
    HttpResponse.json([
      {
        zone: "QUAR",
        zone_type: "quarantine",
        hall: 1,
        aisles: "A-B",
        bay_from: 1,
        bay_to: 5,
        level_from: 1,
        level_to: 1,
        positions: "A",
        inactive: ["A05-1A"],
        single_sku: false,
        max_units: null,
      },
      {
        zone: "PICK",
        zone_type: "pick",
        hall: 3,
        aisles: "A-H,J",
        bay_from: 1,
        bay_to: 12,
        level_from: 1,
        level_to: 5,
        positions: "A-C",
        inactive: [],
        single_sku: true,
        max_units: null,
      },
    ] satisfies Range[]),
  ),

  http.post("*/api/v1/branches/:branch/bins/generate", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branch = String(params.branch);
    if (!can(me, branch, "warehouse.bins.manage"))
      return err(403, "FORBIDDEN", "missing permission warehouse.bins.manage");
    const s = site(branch);
    if (!s) return err(404, "NOT_FOUND", "branch not found");
    const body = (await request.json()) as Schemas["GenerateBinsRequest"];
    const isHq = s.kind === "main_warehouse";
    if (!isHq && !s.site_code)
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        { field: "branch_id", message: "the branch needs a three-letter site code" },
      ]);
    const made: Array<{ code: string; type: string; active: boolean; single: boolean }> = [];
    for (const [i, r] of body.ranges.entries()) {
      const f = (n: string) => `ranges[${i}].${n}`;
      if (!/^[A-Z]{4}$/.test(r.zone))
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: f("zone"), message: "must be four capital letters, such as PICK" },
        ]);
      if (isHq !== (r.hall != null))
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          {
            field: f("hall"),
            message: isHq ? "the main warehouse needs a hall" : "a branch has no halls",
          },
        ]);
      const aisles = letters(r.aisles);
      const positions = letters(r.positions ?? "A");
      if (!aisles || !positions)
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          {
            field: f(aisles ? "positions" : "aisles"),
            message: "letters or spans such as A-C (never I or O)",
          },
        ]);
      const prefix = isHq ? `H${r.hall}` : s.site_code!;
      for (const a of aisles)
        for (let bay = r.bay_from; bay <= r.bay_to; bay++)
          for (let lv = r.level_from ?? 1; lv <= (r.level_to ?? 1); lv++)
            for (const p of positions) {
              const tail = `${a}${String(bay).padStart(2, "0")}-${lv}${p}`;
              made.push({
                code: `${prefix}-${r.zone}-${tail}`,
                type: r.zone_type,
                active: !(r.inactive ?? []).includes(tail),
                single: r.single_sku ?? false,
              });
            }
    }
    if (body.dry_run)
      return HttpResponse.json({ total: made.length, created: 0, already_there: 0, dry_run: true });
    let created = 0;
    for (const m of made) {
      if (bins.some((b) => b.code === m.code)) continue;
      bins.push(makeBin(branch, m.code, m.type, { active: m.active, single_sku: m.single }));
      created += 1;
    }
    return HttpResponse.json({
      total: made.length,
      created,
      already_there: made.length - created,
      dry_run: false,
    });
  }),

  http.patch("*/api/v1/locations/:id/active", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const bin = bins.find((b) => b.id === params.id);
    if (!bin) return err(404, "NOT_FOUND", "location not found");
    if (!can(me, bin.branch_id, "warehouse.bins.manage"))
      return err(403, "FORBIDDEN", "missing permission warehouse.bins.manage");
    const body = (await request.json()) as Schemas["SetLocationActiveRequest"];
    if (body.expected_version !== bin.version)
      return err(409, "VERSION_CONFLICT", "Someone changed it first.");
    if (!body.reason?.trim())
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        { field: "reason", message: "say why" },
      ]);
    if (!body.active && bin.has_stock)
      return err(409, "BIN_HAS_STOCK", "the location still holds stock: move it out first");
    bin.active = body.active;
    bin.version += 1;
    return HttpResponse.json(bin);
  }),

  http.post("*/api/v1/locations/:id/aliases", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const bin = bins.find((b) => b.id === params.id);
    if (!bin) return err(404, "NOT_FOUND", "location not found");
    if (!can(me, bin.branch_id, "warehouse.bins.manage"))
      return err(403, "FORBIDDEN", "missing permission warehouse.bins.manage");
    const body = (await request.json()) as Schemas["AddLocationAliasRequest"];
    const alias = body.alias.trim().toUpperCase();
    if (!body.reason?.trim())
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        { field: "reason", message: "say why" },
      ]);
    if (bins.some((b) => b.active && b.code === alias))
      return err(
        409,
        "ALIAS_IS_LIVE",
        `${alias} is an open location's code: retire that location first`,
      );
    if (bins.some((b) => b.aliases.includes(alias)))
      return err(409, "DUPLICATE_ALIAS", `${alias} already leads to a location`);
    bin.aliases = [...bin.aliases, alias].sort();
    return HttpResponse.json(bin, { status: 201 });
  }),

  http.get("*/api/v1/locations/lookup", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const code = (new URL(request.url).searchParams.get("code") ?? "").trim().toUpperCase();
    const direct = bins.find((b) => b.code === code && b.active);
    const aliased = bins.find((b) => b.aliases.includes(code));
    const retired = bins.find((b) => b.code === code);
    const found = direct ?? aliased ?? retired;
    if (!found || !can(me, found.branch_id, ...READ))
      return err(404, "NOT_FOUND", "location not found");
    return HttpResponse.json({ location: found, via_alias: !direct && aliased ? code : null });
  }),

  http.get("*/api/v1/branches/:branch/bins/labels", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, String(params.branch), "warehouse.labels.print"))
      return err(403, "FORBIDDEN", "missing permission warehouse.labels.print");
    return pdf(`bin-labels-${new URL(request.url).searchParams.get("zone") ?? "site"}`);
  }),

  http.get("*/api/v1/branches/:branch/bins/aisle-signs", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, String(params.branch), "warehouse.labels.print"))
      return err(403, "FORBIDDEN", "missing permission warehouse.labels.print");
    return pdf(`aisle-signs-${new URL(request.url).searchParams.get("zone") ?? "site"}`);
  }),

  http.get("*/api/v1/compliance/labels/:id/pdf", () => pdf("label-zone")),
];
