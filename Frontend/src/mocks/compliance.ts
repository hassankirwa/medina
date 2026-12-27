//! Mock compliance and codes (warehouse plan section 9). Like the API: everyone reads the demo
//! status; reading settings needs compliance.read or .manage; changing needs compliance.manage;
//! every change writes history; go-live is refused while a 952 prefix or GLN or a DEMO value
//! remains. GLNs are the plan's demo values (GS1 example prefix 952).

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { branches, personas } from "./personas";

type Site = Schemas["SiteComplianceDto"];
type History = Schemas["ComplianceHistoryDto"];
type Label = Schemas["IssuedLabelDto"];

const T = "2026-12-24T08:00:00Z";
const DEFAULTS: Record<string, string> = {
  "gs1.mode": "demo",
  "gs1.company_prefix": "9521234",
  "gs1.sscc_extension_digit": "3",
  "gs1.sscc_next_serial": "1001",
  "gs1.require_pack_serial": "false",
  "ppb.reporting_mode": "off",
  "etims.environment": "sandbox",
  "storage.ambient_max_c": "30",
  "storage.max_humidity": "75",
  "storage.cold_min_c": "2",
  "storage.cold_max_c": "8",
  "storage.readings_per_day": "2",
  "calibration.interval_months": "12",
  "mapping.repeat_months": "24",
  "self_inspection.per_year": "2",
  "licence.warn_days": "90, 60, 30, 7",
  "expiry.warn_days": "180, 90, 30",
  "picking.round_up_percent": "10",
  "records.retention_years_narcotics": "5",
  "records.retention_years_stock": "2",
  "records.retention_years_sales": "5",
  "layout.confirmed": "false",
  "vat.classes_required": "false",
  "daily_close.start_date": "2026-12-01",
  "payments.alert_repeat_minutes": "2",
  "payments.escalate_minutes": "5",
};

let values: Record<string, string> = {};
let version = 1;
let sites: Site[] = [];
let history: History[] = [];
let labels: Label[] = [];

function site(
  b: (typeof branches)["main"],
  v: Record<string, string>,
  features: string[] = [],
): Site {
  return {
    branch_id: b.id,
    branch_code: b.code,
    branch_name: b.name,
    kind: b.kind,
    active: true,
    values: v,
    version: Object.keys(v).length ? 1 : 0,
    updated_by_name: Object.keys(v).length ? "Hassan Kirwa" : null,
    updated_at: Object.keys(v).length ? T : null,
    features,
  };
}

export function resetCompliance(): void {
  values = { ...DEFAULTS };
  version = 1;
  sites = [
    site(branches.main, {
      "site.site_code": "HQ",
      "site.town": "Nairobi",
      "site.gln": "9521234000013",
      "site.ppb_licence_no": "DEMO-PPB-PREM-0001",
      "site.ppb_licence_expires_on": "2027-12-31",
    }),
    site(
      branches.mombasa,
      {
        "site.site_code": "MSA",
        "site.town": "Mombasa",
        "site.gln": "9521234000181",
        "site.etims_branch_id": "08",
        "site.route_code": "C",
        "site.route_stop": "1",
        "site.ppb_licence_no": "DEMO-PPB-PREM-0009",
        "site.ppb_licence_expires_on": "2027-12-31",
      },
      ["bins"],
    ),
    site(branches.kisumu, {}),
  ];
  history = [];
  labels = [];
}
resetCompliance();

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function can(me: Me | null, perm: string): boolean {
  return !!me && me.organization_permissions.includes(perm);
}

function err(status: number, code: string, message: string, fields?: unknown[]) {
  return HttpResponse.json(
    { code, message, request_id: "mock-compliance", details: fields ? { fields } : {} },
    { status },
  );
}

/** GS1 mod-10, as the backend's one GS1 module. */
export function checkDigitOk(digits: string): boolean {
  if (!/^[0-9]{2,30}$/.test(digits)) return false;
  const body = digits.slice(0, -1);
  let sum = 0;
  [...body].reverse().forEach((d, i) => (sum += Number(d) * (i % 2 === 0 ? 3 : 1)));
  return (10 - (sum % 10)) % 10 === Number(digits.slice(-1));
}

function record(
  branch: Site | null,
  setting: string,
  oldV: string | null,
  newV: string | null,
  reason: string,
) {
  history.unshift({
    id: `00000000-0000-7000-8000-${String(history.length + 1).padStart(12, "0")}`,
    branch_id: branch?.branch_id ?? null,
    branch_code: branch?.branch_code ?? null,
    setting,
    old_value: oldV,
    new_value: newV,
    reason,
    changed_by_name: "Hassan Kirwa",
    changed_at: new Date().toISOString(),
  });
}

function blockers() {
  const out: Schemas["GoLiveBlockerDto"][] = [];
  if (values["gs1.company_prefix"]?.startsWith("952"))
    out.push({
      code: "DEMO_PREFIX",
      site: null,
      message: "the GS1 company prefix is still GS1's example (952)",
    });
  if (values["layout.confirmed"] !== "true")
    out.push({
      code: "LAYOUT_NOT_CONFIRMED",
      site: null,
      message: "hall sizes and bins have not been confirmed against real measurements",
    });
  for (const s of sites.filter((x) => x.active)) {
    const v = s.values;
    if (!v["site.site_code"]) {
      out.push({
        code: "SITE_DETAILS_MISSING",
        site: s.branch_code,
        message: "has no compliance details",
      });
      continue;
    }
    if (!v["site.gln"])
      out.push({ code: "GLN_MISSING", site: s.branch_code, message: "has no GLN" });
    else if (v["site.gln"].startsWith("952"))
      out.push({
        code: "DEMO_GLN",
        site: s.branch_code,
        message: "GLN is still a demo number (952)",
      });
    for (const [k, val] of Object.entries(v))
      if (val.toUpperCase().includes("DEMO"))
        out.push({
          code: "DEMO_VALUE",
          site: s.branch_code,
          message: `${k} still holds a DEMO value`,
        });
  }
  return out;
}

function settingsDto(): Schemas["ComplianceSettingsDto"] {
  return { values: { ...values }, version, updated_by_name: null, updated_at: T };
}

export const complianceHandlers = [
  http.get("*/api/v1/compliance/status", ({ request }) => {
    if (!who(request)) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const demo = values["gs1.mode"] === "demo";
    return HttpResponse.json({
      mode: values["gs1.mode"],
      watermark: demo ? "DEMO – NOT FOR REAL STOCK" : null,
    });
  }),
  http.get("*/api/v1/compliance/settings", ({ request }) => {
    const me = who(request);
    if (!can(me, "compliance.read") && !can(me, "compliance.manage"))
      return err(403, "FORBIDDEN", "Your roles don't allow this.");
    return HttpResponse.json(settingsDto());
  }),
  http.patch("*/api/v1/compliance/settings", async ({ request }) => {
    const me = who(request);
    if (!can(me, "compliance.manage")) return err(403, "FORBIDDEN", "Your roles don't allow this.");
    const body = (await request.json()) as Schemas["UpdateComplianceSettingsRequest"];
    if (body.expected_version !== version)
      return err(409, "VERSION_CONFLICT", "The record was changed by someone else.");
    if (!body.reason?.trim())
      return err(422, "VALIDATION_FAILED", "validation failed", [
        { field: "reason", message: "say why" },
      ]);
    const fields: { field: string; message: string }[] = [];
    for (const [k, v] of Object.entries(body.changes)) {
      if (!(k in DEFAULTS) || k === "gs1.mode" || k === "gs1.sscc_next_serial")
        fields.push({ field: `changes.${k}`, message: "cannot be set here" });
      else if (k === "gs1.company_prefix" && !/^[0-9]{6,12}$/.test(v))
        fields.push({ field: `changes.${k}`, message: "company prefix must be 6-12 digits" });
      else if (k === "ppb.reporting_mode" && v !== "off" && values["gs1.mode"] === "demo")
        fields.push({ field: `changes.${k}`, message: "PPB reporting is blocked in demo mode" });
      else if (k === "etims.environment" && v !== "sandbox" && values["gs1.mode"] === "demo")
        fields.push({ field: `changes.${k}`, message: "production eTIMS is blocked in demo mode" });
    }
    if (fields.length) return err(422, "VALIDATION_FAILED", "validation failed", fields);
    for (const [k, v] of Object.entries(body.changes))
      if (values[k] !== v) {
        record(null, k, values[k] ?? null, v, body.reason);
        values[k] = v;
      }
    version += 1;
    return HttpResponse.json(settingsDto());
  }),
  http.get("*/api/v1/compliance/sites", ({ request }) => {
    const me = who(request);
    if (!can(me, "compliance.read") && !can(me, "compliance.manage"))
      return err(403, "FORBIDDEN", "Your roles don't allow this.");
    return HttpResponse.json(sites);
  }),
  http.patch("*/api/v1/compliance/sites/:id", async ({ request, params }) => {
    const me = who(request);
    if (!can(me, "compliance.manage")) return err(403, "FORBIDDEN", "Your roles don't allow this.");
    const s = sites.find((x) => x.branch_id === params.id);
    if (!s) return err(404, "NOT_FOUND", "branch not found");
    const body = (await request.json()) as Schemas["UpdateSiteComplianceRequest"];
    if (body.expected_version !== s.version)
      return err(409, "VERSION_CONFLICT", "The record was changed by someone else.");
    const gln = body.changes["site.gln"];
    if (gln && !(gln.length === 13 && checkDigitOk(gln)))
      return err(422, "VALIDATION_FAILED", "validation failed", [
        { field: "changes.site.gln", message: "GLN check digit is wrong" },
      ]);
    if (gln && sites.some((o) => o !== s && o.values["site.gln"] === gln))
      return err(409, "DUPLICATE_GLN", "another site already has this GLN");
    for (const [k, v] of Object.entries(body.changes)) {
      const old = s.values[k] ?? null;
      if ((old ?? "") === v) continue;
      record(s, k, old, v || null, body.reason ?? "");
      if (v) s.values[k] = v;
      else delete s.values[k];
    }
    s.version += 1;
    s.updated_at = new Date().toISOString();
    return HttpResponse.json(s);
  }),
  http.put("*/api/v1/compliance/sites/:id/features/:flag", async ({ request, params }) => {
    const me = who(request);
    if (!can(me, "compliance.manage")) return err(403, "FORBIDDEN", "Your roles don't allow this.");
    const s = sites.find((x) => x.branch_id === params.id);
    if (!s) return err(404, "NOT_FOUND", "branch not found");
    const body = (await request.json()) as Schemas["SetFeatureRequest"];
    const flag = String(params.flag);
    const was = s.features.includes(flag);
    if (was !== body.enabled) {
      s.features = body.enabled
        ? [...s.features, flag].sort()
        : s.features.filter((f) => f !== flag);
      record(s, `feature.${flag}`, String(was), String(body.enabled), body.reason ?? "");
    }
    return HttpResponse.json(s);
  }),
  http.get("*/api/v1/compliance/history", ({ request }) => {
    const me = who(request);
    if (!can(me, "compliance.read") && !can(me, "compliance.manage"))
      return err(403, "FORBIDDEN", "Your roles don't allow this.");
    const url = new URL(request.url);
    const branch = url.searchParams.get("branch_id");
    return HttpResponse.json({
      items: history.filter((h) => !branch || h.branch_id === branch),
      next_cursor: null,
    });
  }),
  http.get("*/api/v1/compliance/labels", () =>
    HttpResponse.json({ items: labels, next_cursor: null }),
  ),
  http.post("*/api/v1/compliance/labels", async ({ request }) => {
    const me = who(request);
    if (!can(me, "compliance.manage")) return err(403, "FORBIDDEN", "Your roles don't allow this.");
    const body = (await request.json()) as Schemas["IssueLabelRequest"];
    const s = sites.find((x) => x.branch_id === body.branch_id);
    const gln = s?.values["site.gln"];
    if (!s || !gln)
      return err(422, "VALIDATION_FAILED", "validation failed", [
        { field: "branch_id", message: "the site has no GLN yet" },
      ]);
    let element = `(410)${gln}`;
    let sscc: string | null = null;
    if (body.kind === "zone") element = `(414)${gln}(254)${body.zone ?? ""}`;
    if (body.kind === "sscc") {
      const serial = values["gs1.sscc_next_serial"] ?? "1";
      const prefix = values["gs1.company_prefix"] ?? "";
      const bodyDigits = `${values["gs1.sscc_extension_digit"] ?? "0"}${prefix}${serial.padStart(16 - prefix.length, "0")}`;
      const check = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].find((d) => checkDigitOk(bodyDigits + d));
      sscc = bodyDigits + String(check);
      element = `(00)${sscc}`;
      values["gs1.sscc_next_serial"] = String(Number(serial) + 1);
    }
    const label: Label = {
      id: `00000000-0000-7000-9000-${String(labels.length + 1).padStart(12, "0")}`,
      branch_id: s.branch_id,
      kind: body.kind,
      element_string: element,
      site_code: s.values["site.site_code"] ?? "",
      town: s.values["site.town"] ?? "",
      zone: body.kind === "zone" ? (body.zone ?? null) : null,
      sscc,
      demo: values["gs1.mode"] === "demo",
      issued_by_name: "Hassan Kirwa",
      issued_at: new Date().toISOString(),
    };
    labels.unshift(label);
    return HttpResponse.json(label, { status: 201 });
  }),
  http.get("*/api/v1/compliance/go-live", () =>
    HttpResponse.json({ mode: values["gs1.mode"], blockers: blockers(), pending: null }),
  ),
  http.post("*/api/v1/compliance/go-live", () => {
    const b = blockers();
    if (b.length)
      return err(
        409,
        "GO_LIVE_BLOCKED",
        `going live is refused: ${b.length} item(s) on the checklist are not met`,
      );
    return err(409, "GO_LIVE_PENDING", "mock: no second admin to decide");
  }),
  http.post("*/api/v1/gs1/parse", async ({ request }) => {
    const { text } = (await request.json()) as Schemas["ParseBarcodeRequest"];
    const m = /^\(01\)([0-9]{14})(?:\(17\)([0-9]{6}))?(?:\(10\)(.+))?$/.exec(text.trim());
    if (!m?.[1])
      return err(422, "GS1_INVALID", "mock: try (01)09521234001010(17)271130(10)PCM2611T");
    if (!checkDigitOk(m[1])) return err(422, "GS1_INVALID", "(01) GTIN check digit is wrong");
    const fields: Schemas["ParsedFieldDto"][] = [
      { ai: "01", title: "GTIN", value: m[1], date: null },
    ];
    if (m[2])
      fields.push({
        ai: "17",
        title: "USE BY",
        value: m[2],
        date: `20${m[2].slice(0, 2)}-${m[2].slice(2, 4)}-${m[2].slice(4, 6)}`,
      });
    if (m[3]) fields.push({ ai: "10", title: "BATCH/LOT", value: m[3], date: null });
    return HttpResponse.json({ element_string: text.trim(), fields });
  }),
];
