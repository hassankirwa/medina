//! Mock products and scanning (warehouse plan Phase 3). Like the API: handling is read with
//! catalogue.read and written with warehouse.products.flag; pack levels are written with
//! catalogue.draft; a scan needs stock or label access at the site and a move needs
//! warehouse.stock.move. An expired pack is refused for every action. The same
//! Idempotency-Key returns the first answer. GTINs use the demo prefix 952.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { personas } from "./personas";

type Handling = Schemas["ProductHandlingDto"];
type Levels = Schemas["SkuPackLevelsDto"];
type Scan = Schemas["ScanResultDto"];

const BOX_GTIN = "09521234001010";
const UNITS = ["tablet", "strip", "box", "carton"];

let handling = new Map<string, Handling>();
let levels = new Map<string, Levels>();
let scans: Scan[] = [];
let answers = new Map<string, Scan>();
let seq = 0;

export function resetScanning() {
  handling = new Map();
  levels = new Map();
  scans = [];
  answers = new Map();
  seq = 0;
}

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function org(me: Me, perm: string) {
  return (
    me.organization_permissions.includes(perm) ||
    me.branches.some((b) => b.permissions.includes(perm))
  );
}

function at(me: Me, branchId: string, ...perms: string[]) {
  const here = me.branches.find((b) => b.branch.id === branchId)?.permissions ?? [];
  return perms.some((p) => here.includes(p));
}

function err(status: number, code: string, message: string, fields?: unknown[]) {
  return HttpResponse.json(
    { code, message, request_id: "mock", ...(fields ? { details: { fields } } : {}) },
    { status },
  );
}

function handlingOf(productId: string): Handling {
  return (
    handling.get(productId) ?? {
      product_id: productId,
      is_controlled: null,
      storage_min_tenths_c: null,
      storage_max_tenths_c: null,
      lookalike_group: null,
      slow_mover: false,
      cold_chain: false,
      lookalikes: [],
      version: 0,
      updated_at: null,
    }
  );
}

function levelsOf(skuId: string): Levels {
  return (
    levels.get(skuId) ?? {
      sku_id: skuId,
      pack: null,
      case: null,
      pallet: null,
      units: UNITS,
      version: 0,
    }
  );
}

const PACKS: Record<string, number> = { tablet: 0, strip: 1, box: 10, carton: 100 };

function level(unit: string | null | undefined, pack: string) {
  if (!unit) return null;
  const n = PACKS[unit] ?? 0;
  const p = PACKS[pack] ?? 1;
  return {
    unit_code: unit,
    packs: p > 0 && n % p === 0 ? n / p : null,
    gtin: unit === "box" ? BOX_GTIN : null,
  };
}

/** Reads the human-readable form `(01)…(17)…(10)…(21)…` or the raw form with `]d2`. */
function parse(raw: string): Record<string, string> | null {
  const human = [...raw.matchAll(/\((\d{2,4})\)([^(]+)/g)];
  if (human.length > 0) return Object.fromEntries(human.map((m) => [m[1]!, m[2]!]));
  // The group separator (ASCII 29) becomes "|" so the pattern needs no control character.
  const text = raw
    .replace(/^\][a-zA-Z]\d/, "")
    .split(String.fromCharCode(29))
    .join("|");
  if (/^\d{8,14}$/.test(text)) return { "01": text.padStart(14, "0") };
  const m = /^01(\d{14})(?:17(\d{6}))?(?:10([^|]+))?\|?(?:21(.+))?$/.exec(text);
  if (!m) return null;
  const out: Record<string, string> = { "01": m[1]! };
  if (m[2]) out["17"] = m[2];
  if (m[3]) out["10"] = m[3];
  if (m[4]) out["21"] = m[4];
  return out;
}

function expiryOf(yymmdd: string): string {
  const y = 2000 + Number(yymmdd.slice(0, 2));
  const mo = Number(yymmdd.slice(2, 4));
  const d = Number(yymmdd.slice(4, 6));
  const day = d === 0 ? new Date(Date.UTC(y, mo, 0)).getUTCDate() : d;
  return `${y}-${String(mo).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
}

function refuse(code: string, message: string) {
  return { code, message };
}

export const scanningHandlers = [
  http.get("*/api/v1/products/:productId/handling", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in.");
    if (!org(me, "catalogue.read") && !org(me, "catalogue.draft"))
      return err(403, "FORBIDDEN", "Not allowed.");
    return HttpResponse.json(handlingOf(String(params.productId)));
  }),

  http.put("*/api/v1/products/:productId/handling", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in.");
    if (!org(me, "warehouse.products.flag")) return err(403, "FORBIDDEN", "Not allowed.");
    const body = (await request.json()) as Schemas["ProductHandlingRequest"];
    const current = handlingOf(String(params.productId));
    if (body.expected_version !== current.version)
      return err(409, "VERSION_CONFLICT", "Someone changed this first.");
    const min = body.storage_min_tenths_c ?? null;
    const max = body.storage_max_tenths_c ?? null;
    if ((min === null) !== (max === null))
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        { field: "storage_max_tenths_c", message: "give both, or neither" },
      ]);
    if (min !== null && max !== null && min >= max)
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        {
          field: "storage_min_tenths_c",
          message: "the lowest temperature must be below the highest",
        },
      ]);
    const next: Handling = {
      ...current,
      is_controlled: body.is_controlled ?? null,
      storage_min_tenths_c: min,
      storage_max_tenths_c: max,
      lookalike_group: body.lookalike_group?.trim().replace(/\s+/g, " ") || null,
      slow_mover: body.slow_mover ?? false,
      version: current.version + 1,
      updated_at: new Date().toISOString(),
    };
    handling.set(String(params.productId), next);
    return HttpResponse.json(next);
  }),

  http.get("*/api/v1/skus/:skuId/pack-levels", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in.");
    return HttpResponse.json(levelsOf(String(params.skuId)));
  }),

  http.put("*/api/v1/skus/:skuId/pack-levels", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in.");
    if (!org(me, "catalogue.draft")) return err(403, "FORBIDDEN", "Not allowed.");
    const body = (await request.json()) as Schemas["SkuPackLevelsRequest"];
    const current = levelsOf(String(params.skuId));
    if (body.expected_version !== current.version)
      return err(409, "VERSION_CONFLICT", "Someone changed this first.");
    const next: Levels = {
      ...current,
      pack: level(body.pack_unit, body.pack_unit),
      case: level(body.case_unit, body.pack_unit),
      pallet: level(body.pallet_unit, body.pack_unit),
      version: current.version + 1,
    };
    levels.set(String(params.skuId), next);
    return HttpResponse.json(next);
  }),

  http.get("*/api/v1/warehouse/product-gaps", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in.");
    if (!org(me, "catalogue.read") && !org(me, "catalogue.draft"))
      return err(403, "FORBIDDEN", "Not allowed.");
    const missing = new URL(request.url).searchParams.get("missing");
    const rows = [
      {
        product_id: "10000000-0000-4000-8000-000000000001",
        product_name: "Amoxicillin 500mg capsules",
        sku_id: "20000000-0000-4000-8000-000000000001",
        sku_label: "Amoxicillin 500mg capsules, box of 100",
        stock_code: 1001,
        missing: ["pack_gtin", "case_size", "controlled_flag"],
      },
      {
        product_id: "10000000-0000-4000-8000-000000000002",
        product_name: "Insulin glargine 100 IU/mL",
        sku_id: "20000000-0000-4000-8000-000000000002",
        sku_label: "Insulin glargine pen",
        stock_code: 1002,
        missing: ["temperature_limits"],
      },
    ].filter((r) => !missing || r.missing.includes(missing));
    return HttpResponse.json({ skus: 12, complete: 10, rows });
  }),

  http.get("*/api/v1/branches/:branchId/scans", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in.");
    return HttpResponse.json(scans.filter((s) => s.branch_id === params.branchId).slice(0, 20));
  }),

  http.post("*/api/v1/scans", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in.");
    const idem = request.headers.get("Idempotency-Key") ?? "";
    const body = (await request.json()) as Schemas["ScanRequestDto"];
    const site = body.branch_id;
    const reads = [
      "warehouse.stock.move",
      "warehouse.labels.print",
      "warehouse.bins.manage",
      "inventory.stock.read",
    ];
    if (!at(me, site, ...reads)) return err(403, "FORBIDDEN", "Not allowed at this site.");
    if (body.action === "move" && !at(me, site, "warehouse.stock.move"))
      return err(403, "FORBIDDEN", "Moving stock needs the move permission.");
    const seen = answers.get(idem);
    if (seen) return HttpResponse.json(seen);
    if (body.action === "move" && (!body.from_location_id || !body.to_location_id))
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        { field: "from_location_id", message: "scan the location the stock is taken from" },
      ]);

    seq += 1;
    const fields = parse(body.raw.trim());
    const base: Scan = {
      id: `30000000-0000-4000-8000-${String(seq).padStart(12, "0")}`,
      branch_id: site,
      action: body.action,
      entry: body.entry ?? "scanned",
      code_kind: "unknown",
      accepted: false,
      refusal: null,
      gtin: null,
      lot: null,
      expiry_printed: null,
      expires_on: null,
      serial: null,
      sscc: null,
      sku: null,
      batch: null,
      location: null,
      posting_id: null,
      event_time: new Date().toISOString(),
    };
    let result: Scan;
    if (fields && fields["01"]) {
      const gtin = fields["01"];
      const expiry = fields["17"] ? expiryOf(fields["17"]) : null;
      const known = gtin === BOX_GTIN;
      const expired = expiry !== null && expiry <= new Date().toISOString().slice(0, 10);
      const sku = known
        ? {
            sku_id: "20000000-0000-4000-8000-000000000009",
            product_id: "10000000-0000-4000-8000-000000000009",
            label: "Paracetamol 500mg tablets, box of 100",
            stock_code: 1009,
            unit_code: "box",
            is_controlled: false,
            cold_chain: false,
            lookalike_group: null,
          }
        : null;
      const refusal = !known
        ? refuse("UNKNOWN_GTIN", "no approved product carries this GTIN")
        : expired
          ? refuse("PACK_EXPIRED", "this pack has expired: do not use or move it as stock")
          : null;
      result = {
        ...base,
        code_kind: body.raw.includes("(") || body.raw.startsWith("]") ? "gs1" : "gtin",
        accepted: refusal === null,
        refusal,
        gtin,
        lot: fields["10"] ?? null,
        expiry_printed: fields["17"] ?? null,
        expires_on: expiry,
        serial: fields["21"] ?? null,
        sku,
        posting_id:
          refusal === null && body.action === "move"
            ? `40000000-0000-4000-8000-${String(seq).padStart(12, "0")}`
            : null,
      };
    } else if (/^[A-Z0-9]+[.-][A-Z0-9.-]+$/i.test(body.raw.trim())) {
      result = {
        ...base,
        code_kind: "location",
        accepted: true,
        location: {
          location_id: `50000000-0000-4000-8000-${String(seq).padStart(12, "0")}`,
          branch_id: site,
          code: body.raw.trim().toUpperCase(),
          zone_type: "pick",
          active: true,
          via_alias: null,
        },
      };
    } else {
      result = {
        ...base,
        refusal: refuse(
          "UNKNOWN_CODE",
          "Medina does not know this code: not a product, pallet or location",
        ),
      };
    }
    answers.set(idem, result);
    scans.unshift(result);
    return HttpResponse.json(result);
  }),
];
