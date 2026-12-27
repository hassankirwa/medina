//! Settings → Compliance and codes (warehouse plan section 9, Phase 1): the organization's GS1,
//! PPB, eTIMS and storage settings; each site's codes, licences and feature flags; the go-live
//! checklist; labels that keep their codes; a barcode checker; and the history of every
//! change. Admins change (compliance.manage); quality, finance, directors and auditors view.
//! Every change needs a reason, kept in the history.

import { useState, type ReactNode } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField, TextField } from "../../../components/Form";
import { Dialog } from "../../../components/Dialog";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { NoAccess } from "../../products/ProductsShell";
import { SettingsShell } from "../SettingsShell";
import {
  complianceAccess,
  useComplianceHistory,
  useComplianceSettings,
  useComplianceSites,
  useGoLiveChecklist,
  useIssueLabel,
  useLabels,
  useParseBarcode,
  useRequestGoLive,
  useSetFeature,
  useUpdateComplianceSettings,
  useUpdateSite,
  type SiteCompliance,
} from "./api";

/** Organization settings in plan order, with what people call them. */
const ORG_SETTINGS: { key: string; label: string; hint?: string; readOnly?: boolean }[] = [
  {
    key: "gs1.mode",
    label: "Mode",
    hint: "Changes only through the go-live checklist",
    readOnly: true,
  },
  {
    key: "gs1.company_prefix",
    label: "GS1 company prefix",
    hint: "From GS1 Kenya; real Kenyan prefixes begin with 616",
  },
  { key: "gs1.sscc_extension_digit", label: "SSCC extension digit", hint: "0-9" },
  {
    key: "gs1.sscc_next_serial",
    label: "Next SSCC serial",
    hint: "Moves up only, when a box label is issued",
    readOnly: true,
  },
  {
    key: "gs1.require_pack_serial",
    label: "Require pack serial numbers",
    hint: "true or false; only when the law requires it",
  },
  {
    key: "ppb.reporting_mode",
    label: "PPB reporting",
    hint: "off, export or api; blocked in demo mode",
  },
  {
    key: "etims.environment",
    label: "eTIMS environment",
    hint: "sandbox or production; production is blocked in demo mode",
  },
  { key: "storage.ambient_max_c", label: "Ambient maximum (°C)" },
  { key: "storage.max_humidity", label: "Maximum humidity (%)" },
  { key: "storage.cold_min_c", label: "Cold room minimum (°C)" },
  { key: "storage.cold_max_c", label: "Cold room maximum (°C)" },
  { key: "storage.readings_per_day", label: "Temperature readings per day" },
  { key: "calibration.interval_months", label: "Calibration every (months)" },
  { key: "mapping.repeat_months", label: "Temperature mapping every (months)" },
  { key: "self_inspection.per_year", label: "Self-inspections per year" },
  {
    key: "licence.warn_days",
    label: "Warn before a licence expires (days)",
    hint: "Such as 90, 60, 30, 7",
  },
  {
    key: "expiry.warn_days",
    label: "Warn before stock expires (days)",
    hint: "Such as 180, 90, 30",
  },
  { key: "picking.round_up_percent", label: "Round up to a full case within (%)" },
  { key: "records.retention_years_narcotics", label: "Keep narcotics records (years)" },
  { key: "records.retention_years_stock", label: "Keep stock records (years)" },
  { key: "records.retention_years_sales", label: "Keep purchase and sale records (years)" },
  {
    key: "layout.confirmed",
    label: "Hall sizes and bins confirmed",
    hint: "true only once the site is measured",
  },
  {
    key: "vat.classes_required",
    label: "Every product needs an approved VAT class",
    hint: "true or false; when true, a product without one can't be invoiced",
  },
  {
    key: "daily_close.start_date",
    label: "Branches close every day from",
    hint: "YYYY-MM-DD; days before it are not asked for",
  },
  {
    key: "payments.alert_repeat_minutes",
    label: "Remind about a waiting payment after (minutes)",
    hint: "1-60",
  },
  {
    key: "payments.escalate_minutes",
    label: "Tell the head of branch after (minutes)",
    hint: "1-240",
  },
];

const SITE_FIELDS: { key: string; label: string; hint?: string }[] = [
  {
    key: "site.site_code",
    label: "Site code",
    hint: "2 letters for HQ, 3 for a branch: bin codes start with it",
  },
  { key: "site.town", label: "Town", hint: "Printed in large letters on every label" },
  { key: "site.legal_name", label: "Registered legal name" },
  { key: "site.gln", label: "GLN", hint: "13 digits with a valid check digit" },
  { key: "site.etims_branch_id", label: "eTIMS branch ID", hint: "Required for a site that sells" },
  { key: "site.ppb_licence_no", label: "PPB premises licence number" },
  { key: "site.ppb_licence_expires_on", label: "Licence expires", hint: "YYYY-MM-DD" },
  { key: "site.facility_360_id", label: "Facility 360 ID" },
  { key: "site.pharmacist_name", label: "Pharmacist in charge" },
  { key: "site.pharmacist_registration", label: "Pharmacist registration number" },
  { key: "site.practice_360_id", label: "Practice 360 ID" },
  { key: "site.route_code", label: "Route", hint: "One letter, such as A" },
  { key: "site.route_stop", label: "Stop on the route", hint: "Blank: on premises" },
];

const FEATURES: { flag: string; label: string }[] = [
  { flag: "bins", label: "Bins and labels (phase 2)" },
  { flag: "scanning", label: "Scanning (phase 3)" },
  { flag: "receiving_qa", label: "Receiving and QA (phase 4)" },
  { flag: "putaway", label: "Put-away and refill (phase 5)" },
  { flag: "pick_pack", label: "Pick, pack and check (phase 6)" },
  { flag: "dispatch", label: "Dispatch and transfers (phase 7)" },
  { flag: "returns_recalls", label: "Returns, recalls and counts (phase 8)" },
  { flag: "temperature", label: "Temperature and reporting (phase 9)" },
];

function fieldErrors(error: unknown): Record<string, string> {
  const fields = (error as { fields?: { field: string; message: string }[] } | null)?.fields ?? [];
  return Object.fromEntries(fields.map((f) => [f.field, f.message]));
}

function Panel({
  title,
  children,
  action,
}: {
  title: string;
  children: ReactNode;
  action?: ReactNode;
}) {
  return (
    <section className="glass flex flex-col gap-4 p-5">
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-lg font-bold text-ink">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  );
}

function OrgSettingsPanel({ manage }: { manage: boolean }) {
  const settings = useComplianceSettings();
  const update = useUpdateComplianceSettings();
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<Record<string, string>>({});
  const [reason, setReason] = useState("");
  if (settings.isPending) return <Spinner />;
  if (settings.error) return <ErrorNotice error={settings.error} />;
  const values = settings.data.values;
  const errors = fieldErrors(update.error);
  const start = () => {
    setDraft({ ...values });
    setReason("");
    update.reset();
    setOpen(true);
  };
  const save = () => {
    const changes = Object.fromEntries(
      Object.entries(draft).filter(
        ([k, v]) => values[k] !== v && !ORG_SETTINGS.find((s) => s.key === k)?.readOnly,
      ),
    );
    update.mutate(
      { expected_version: settings.data.version, changes, reason },
      { onSuccess: () => setOpen(false) },
    );
  };
  return (
    <Panel
      title="Organization settings"
      action={
        manage && (
          <button type="button" className="btn btn-outline" onClick={start}>
            Change settings
          </button>
        )
      }
    >
      <dl className="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-2" data-testid="org-settings">
        {ORG_SETTINGS.map((s) => (
          <div key={s.key} className="flex justify-between gap-3 border-b border-line/60 py-1.5">
            <dt className="text-ink-muted">{s.label}</dt>
            <dd className="font-semibold text-ink tabular-nums">{values[s.key] ?? "–"}</dd>
          </div>
        ))}
      </dl>
      <Dialog open={open} onOpenChange={setOpen} title="Change organization settings">
        <div className="flex flex-col gap-3">
          {ORG_SETTINGS.filter((s) => !s.readOnly).map((s) => (
            <TextField
              key={s.key}
              label={s.label}
              hint={s.hint}
              value={draft[s.key] ?? ""}
              onChange={(v) => setDraft((d) => ({ ...d, [s.key]: v }))}
              error={errors[`changes.${s.key}`]}
            />
          ))}
          <TextField
            label="Why"
            value={reason}
            onChange={setReason}
            error={errors.reason}
            required
          />
          {update.error && !Object.keys(errors).length && <ErrorNotice error={update.error} />}
          <button
            type="button"
            className="btn btn-primary"
            disabled={update.isPending}
            onClick={save}
          >
            Save changes
          </button>
        </div>
      </Dialog>
    </Panel>
  );
}

function SiteDialog({ site, onClose }: { site: SiteCompliance; onClose: () => void }) {
  const update = useUpdateSite();
  const feature = useSetFeature();
  const [draft, setDraft] = useState<Record<string, string>>({ ...site.values });
  const [reason, setReason] = useState("");
  const errors = fieldErrors(update.error);
  const save = () => {
    const changes = Object.fromEntries(
      SITE_FIELDS.map((f): [string, string] => [f.key, draft[f.key] ?? ""]).filter(
        ([k, v]) => (site.values[k] ?? "") !== v,
      ),
    );
    update.mutate(
      { branchId: site.branch_id, body: { expected_version: site.version, changes, reason } },
      { onSuccess: onClose },
    );
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`${site.branch_code} · ${site.branch_name}`}
    >
      <div className="flex flex-col gap-3">
        {SITE_FIELDS.map((f) => (
          <TextField
            key={f.key}
            label={f.label}
            hint={f.hint}
            value={draft[f.key] ?? ""}
            onChange={(v) => setDraft((d) => ({ ...d, [f.key]: v }))}
            error={errors[`changes.${f.key}`]}
          />
        ))}
        <TextField label="Why" value={reason} onChange={setReason} error={errors.reason} required />
        {update.error && !Object.keys(errors).length && <ErrorNotice error={update.error} />}
        <button
          type="button"
          className="btn btn-primary"
          disabled={update.isPending}
          onClick={save}
        >
          Save site
        </button>
        <h3 className="mt-3 text-sm font-bold text-ink">Features at this site</h3>
        <p className="text-xs text-ink-subtle">
          Uses the reason above. Each switch is kept in the history.
        </p>
        {FEATURES.map((f) => {
          const on = site.features.includes(f.flag);
          return (
            <label key={f.flag} className="flex items-center justify-between gap-3 text-sm">
              {f.label}
              <input
                type="checkbox"
                checked={on}
                disabled={feature.isPending || !reason.trim()}
                onChange={() =>
                  feature.mutate(
                    { branchId: site.branch_id, flag: f.flag, enabled: !on, reason },
                    { onSuccess: onClose },
                  )
                }
              />
            </label>
          );
        })}
        {feature.error && <ErrorNotice error={feature.error} />}
      </div>
    </Dialog>
  );
}

function SitesPanel({ manage }: { manage: boolean }) {
  const sites = useComplianceSites();
  const [editing, setEditing] = useState<SiteCompliance | null>(null);
  if (sites.isPending) return <Spinner />;
  if (sites.error) return <ErrorNotice error={sites.error} />;
  return (
    <Panel title="Sites">
      <div className="overflow-x-auto">
        <table className="w-full text-left text-sm" data-testid="sites">
          <thead className="text-ink-muted">
            <tr>
              <th className="py-2 pr-3">Branch</th>
              <th className="py-2 pr-3">Site</th>
              <th className="py-2 pr-3">GLN</th>
              <th className="py-2 pr-3">eTIMS</th>
              <th className="py-2 pr-3">PPB licence</th>
              <th className="py-2 pr-3">Route</th>
              <th className="py-2 pr-3">Features</th>
              <th className="py-2" />
            </tr>
          </thead>
          <tbody>
            {sites.data.map((s) => (
              <tr key={s.branch_id} className="border-t border-line/60">
                <td className="py-2 pr-3 font-semibold">
                  {s.branch_code}
                  <span className="block text-xs font-normal text-ink-subtle">{s.branch_name}</span>
                </td>
                <td className="py-2 pr-3">
                  {s.values["site.site_code"] ? (
                    <>
                      <span className="font-semibold">{s.values["site.site_code"]}</span>{" "}
                      {s.values["site.town"]}
                    </>
                  ) : (
                    <span className="text-warning">No details yet</span>
                  )}
                </td>
                <td className="py-2 pr-3 tabular-nums">{s.values["site.gln"] ?? "–"}</td>
                <td className="py-2 pr-3">{s.values["site.etims_branch_id"] ?? "–"}</td>
                <td className="py-2 pr-3">
                  {s.values["site.ppb_licence_no"] ?? "–"}
                  {s.values["site.ppb_licence_expires_on"] && (
                    <span className="block text-xs text-ink-subtle">
                      to {s.values["site.ppb_licence_expires_on"]}
                    </span>
                  )}
                </td>
                <td className="py-2 pr-3">
                  {s.values["site.route_code"]
                    ? `${s.values["site.route_code"]}${s.values["site.route_stop"] ? `, stop ${s.values["site.route_stop"]}` : ""}`
                    : "–"}
                </td>
                <td className="py-2 pr-3 text-xs">{s.features.join(", ") || "–"}</td>
                <td className="py-2 text-right">
                  {manage && (
                    <button type="button" className="btn btn-ghost" onClick={() => setEditing(s)}>
                      Edit
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {editing && <SiteDialog site={editing} onClose={() => setEditing(null)} />}
    </Panel>
  );
}

function GoLivePanel({ manage }: { manage: boolean }) {
  const checklist = useGoLiveChecklist();
  const request = useRequestGoLive();
  const idem = useIdempotencyKey();
  const [reason, setReason] = useState("");
  if (checklist.isPending) return <Spinner />;
  if (checklist.error) return <ErrorNotice error={checklist.error} />;
  const { blockers, pending, mode } = checklist.data;
  return (
    <Panel title="Going live">
      {mode === "live" ? (
        <p className="text-sm text-success">
          Live: real GS1 codes are in use. Going back to demo is not allowed.
        </p>
      ) : (
        <>
          <p className="text-sm text-ink-muted">
            Going live needs every item below cleared and a second admin to approve. Demo codes
            (prefix 952, anything with DEMO) must all be replaced first.
          </p>
          {blockers.length ? (
            <ul className="flex flex-col gap-1 text-sm" data-testid="go-live-blockers">
              {blockers.map((b, i) => (
                <li key={i} className="text-warning">
                  {b.site && <span className="font-semibold">{b.site}: </span>}
                  {b.message}
                </li>
              ))}
            </ul>
          ) : (
            <p className="text-sm text-success">Every checklist item is met.</p>
          )}
          {pending && (
            <p className="text-sm">
              Waiting for a decision: asked by {pending.requested_by_name} ({pending.reason}).
            </p>
          )}
          {manage && !pending && (
            <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
              <TextField
                label="Why go live now"
                value={reason}
                onChange={setReason}
                className="flex-1"
              />
              <button
                type="button"
                className="btn btn-outline"
                disabled={request.isPending}
                onClick={() =>
                  request.mutate({ reason, key: idem.key() }, { onSuccess: () => idem.renew() })
                }
              >
                Ask to go live
              </button>
            </div>
          )}
          {request.error && <ErrorNotice error={request.error} />}
        </>
      )}
    </Panel>
  );
}

function LabelsPanel({ manage }: { manage: boolean }) {
  const labels = useLabels();
  const sites = useComplianceSites();
  const issue = useIssueLabel();
  const idem = useIdempotencyKey();
  const [branchId, setBranchId] = useState("");
  const [kind, setKind] = useState("ship_to");
  const [zone, setZone] = useState("");
  const errors = fieldErrors(issue.error);
  return (
    <Panel title="Labels">
      <p className="text-sm text-ink-muted">
        A label keeps the codes it was issued with, whatever changes later. Labels issued in demo
        mode carry “DEMO – NOT FOR REAL STOCK” and are listed for reprinting at go-live.
      </p>
      {manage && (
        <div className="grid gap-3 sm:grid-cols-4 sm:items-end">
          <SelectField
            label="Site"
            value={branchId}
            onChange={setBranchId}
            placeholder="Choose a site"
            options={(sites.data ?? []).map((s) => ({
              value: s.branch_id,
              label: `${s.branch_code} ${s.values["site.town"] ?? ""}`,
            }))}
            error={errors.branch_id}
          />
          <SelectField
            label="Label"
            value={kind}
            onChange={setKind}
            options={[
              { value: "ship_to", label: "Ship-to branch (410)" },
              { value: "zone", label: "Zone sign (414 + 254)" },
              { value: "sscc", label: "Box or pallet (SSCC)" },
            ]}
          />
          {kind === "zone" ? (
            <TextField
              label="Zone"
              value={zone}
              onChange={setZone}
              placeholder="H1-QUAR"
              error={errors.zone}
            />
          ) : (
            <span />
          )}
          <button
            type="button"
            className="btn btn-outline"
            disabled={issue.isPending || !branchId}
            onClick={() =>
              issue.mutate(
                {
                  body: { branch_id: branchId, kind, zone: kind === "zone" ? zone : null },
                  key: idem.key(),
                },
                { onSuccess: () => idem.renew() },
              )
            }
          >
            Issue label
          </button>
        </div>
      )}
      {issue.error && !Object.keys(errors).length && <ErrorNotice error={issue.error} />}
      <ul className="flex flex-col gap-2 text-sm" data-testid="labels">
        {(labels.data?.items ?? []).map((l) => (
          <li key={l.id} className="flex flex-wrap items-center gap-3 border-b border-line/60 pb-2">
            <span className="font-mono">{l.element_string}</span>
            <span className="text-lg font-bold uppercase">{l.town}</span>
            {l.demo && (
              <span className="rounded bg-warning-50 px-2 text-xs font-semibold text-warning">
                DEMO – NOT FOR REAL STOCK
              </span>
            )}
          </li>
        ))}
      </ul>
    </Panel>
  );
}

function BarcodePanel() {
  const parse = useParseBarcode();
  const [text, setText] = useState("");
  return (
    <Panel title="Check a barcode">
      <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
        <TextField
          label="Scan or type a GS1 code"
          value={text}
          onChange={setText}
          placeholder="(01)09521234001010(17)271130(10)PCM2611T"
          className="flex-1"
        />
        <button
          type="button"
          className="btn btn-outline"
          disabled={!text.trim() || parse.isPending}
          onClick={() => parse.mutate(text)}
        >
          Read it
        </button>
      </div>
      {parse.error && <ErrorNotice error={parse.error} />}
      {parse.data && (
        <dl className="grid gap-1 text-sm" data-testid="parsed">
          {parse.data.fields.map((f) => (
            <div key={f.ai} className="flex gap-3">
              <dt className="w-40 text-ink-muted">
                ({f.ai}) {f.title}
              </dt>
              <dd className="font-semibold">
                {f.value}
                {f.date && <span className="ml-2 font-normal text-ink-subtle">= {f.date}</span>}
              </dd>
            </div>
          ))}
        </dl>
      )}
    </Panel>
  );
}

function HistoryPanel() {
  const history = useComplianceHistory();
  return (
    <Panel title="History">
      {history.error && <ErrorNotice error={history.error} />}
      <ul className="flex flex-col gap-2 text-sm" data-testid="history">
        {(history.data?.items ?? []).map((h) => (
          <li key={h.id} className="border-b border-line/60 pb-2">
            <span className="font-semibold">
              {h.branch_code ? `${h.branch_code} · ` : ""}
              {h.setting}
            </span>{" "}
            {h.old_value ?? "(blank)"} → {h.new_value ?? "(blank)"}
            <span className="block text-xs text-ink-subtle">
              {h.changed_by_name ?? "System"} · {new Date(h.changed_at).toLocaleString()} ·{" "}
              {h.reason}
            </span>
          </li>
        ))}
        {history.data && !history.data.items.length && (
          <li className="text-ink-subtle">No changes yet.</li>
        )}
      </ul>
    </Panel>
  );
}

export function ComplianceSettingsPage() {
  const me = useCurrentMe();
  const access = complianceAccess(me);
  if (!access.read) {
    return (
      <SettingsShell section="compliance" crumbs={[{ label: "Compliance and codes" }]}>
        <NoAccess what="compliance and code settings" />
      </SettingsShell>
    );
  }
  return (
    <SettingsShell section="compliance" crumbs={[{ label: "Compliance and codes" }]}>
      <div className="flex flex-col gap-5 p-4 sm:p-6">
        <OrgSettingsPanel manage={access.manage} />
        <SitesPanel manage={access.manage} />
        <GoLivePanel manage={access.manage} />
        <LabelsPanel manage={access.manage} />
        <BarcodePanel />
        <HistoryPanel />
      </div>
    </SettingsShell>
  );
}
