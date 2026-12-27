//! Finance → Settings → Credit control (plan `finance` phase 8.7; rules 3 and 5): what each
//! credit rule does (off, warn or hold) and its threshold, exempt customers with a reason,
//! releasing when clear and the grace after a person's release, when the rules run, how the
//! suggested limit is worked out, and how a write-off treats VAT. Every number is a sample
//! until the director sets the real ones; it changes only through a proposal someone else
//! approves (ADR 0007).

import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { CheckboxField, Field, SelectField, TextField, inputClass } from "../../../components/Form";
import { useCustomer } from "../../customers/api";
import { CustomerPicker, type PickedCustomer } from "../receipts/CustomerPicker";
import {
  MODE_LABEL,
  RULES,
  RULE_LABEL,
  SAMPLE_CREDIT_CONTROL,
  VAT_LABEL,
  checkCreditControl,
  ruleText,
  type CreditControlValue,
  type RuleMode,
} from "../credit/creditControl";
import { GovernedSetting, type SettingScreen, type ValueEditor } from "./GovernedSetting";
import { SettingsFrame } from "./SettingsFrame";

const MODES: RuleMode[] = ["off", "warn", "hold"];
const modeOptions = MODES.map((m) => ({ value: m, label: MODE_LABEL[m] }));

function CustomerName({ id }: { id: string }) {
  const c = useCustomer(id);
  return <>{c.data ? `${c.data.name} · ${c.data.code}` : "Customer"}</>;
}

function CreditControlView({ value: v }: { value: CreditControlValue }) {
  const exempt = v.exempt ?? [];
  return (
    <div className="flex flex-col gap-4 text-sm">
      <table className="w-full border-collapse">
        <caption className="sr-only">Credit rules</caption>
        <thead className="text-left text-xs font-semibold text-ink-subtle">
          <tr>
            <th scope="col" className="py-1 pr-3">
              Rule
            </th>
            <th scope="col" className="py-1">
              Does
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {RULES.map((r) => (
            <tr key={r}>
              <th scope="row" className="py-1.5 pr-3 text-left font-normal">
                {ruleText(r, v)}
              </th>
              <td className="py-1.5 font-semibold">{MODE_LABEL[v[r].mode]}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <dl className="grid gap-x-6 gap-y-2 sm:grid-cols-2">
        <Fact label="Runs daily at" value={`${v.run_at} Nairobi`} />
        <Fact
          label="Release when clear"
          value={v.release_when_clear ? "Yes, holds the rules made" : "No"}
        />
        <Fact label="Grace after a person releases" value={`${v.release_grace_days} days`} />
        <Fact label="Write-off VAT" value={VAT_LABEL[v.write_off_vat]} />
        <Fact
          label="VAT relief on age"
          value={`Invoices older than ${v.relief_years ?? 3} years`}
        />
        <Fact
          label="Suggested limit"
          value={`${v.suggested_limit.months} months × cover ${v.suggested_limit.cover}, rounded up to ${v.suggested_limit.round_to}; one step lower past terms + ${v.suggested_limit.slow_days} days; at least ${v.suggested_limit.min_months} months of history`}
        />
      </dl>
      <div>
        <p className="font-semibold">Exempt customers ({exempt.length})</p>
        {exempt.length === 0 ? (
          <p className="text-ink-subtle">None.</p>
        ) : (
          <ul aria-label="Exempt customers" className="mt-1 flex flex-col divide-y divide-line">
            {exempt.map((x) => (
              <li key={x.customer_id} className="flex flex-wrap justify-between gap-2 py-1">
                <span className="font-semibold">
                  <CustomerName id={x.customer_id} />
                </span>
                <span className="text-ink-subtle">{x.reason}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}

function Fact({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex flex-col">
      <dt className="text-ink-subtle">{label}</dt>
      <dd className="font-semibold">{value}</dd>
    </div>
  );
}

const int = (s: string) => (s.trim() === "" ? Number.NaN : Number(s));
const show = (n: number) => (Number.isNaN(n) ? "" : String(n));

function NumberField({
  label,
  value,
  onChange,
  error,
  hint,
}: {
  label: string;
  value: number;
  onChange: (n: number) => void;
  error?: string;
  hint?: string;
}) {
  return (
    <TextField
      label={label}
      inputMode="numeric"
      value={show(value)}
      onChange={(s) => onChange(int(s))}
      error={error}
      hint={hint}
    />
  );
}

function CreditControlEditor({ value: v, onChange, errors }: ValueEditor<"credit">) {
  const set = (next: Partial<CreditControlValue>) => onChange({ ...v, ...next });
  const exempt = v.exempt ?? [];
  const [picked, setPicked] = useState<PickedCustomer | null>(null);
  const [reason, setReason] = useState("");
  const [addError, setAddError] = useState<string | null>(null);
  const add = () => {
    if (!picked) return setAddError("Choose a customer.");
    if (exempt.some((x) => x.customer_id === picked.id))
      return setAddError("That customer is already exempt.");
    if (!reason.trim()) return setAddError("Say why this customer is exempt.");
    set({ exempt: [...exempt, { customer_id: picked.id, reason: reason.trim() }] });
    setPicked(null);
    setReason("");
    setAddError(null);
  };

  return (
    <div className="flex flex-col gap-6">
      <fieldset className="flex flex-col gap-4">
        <legend className="mb-2 font-bold">Rules</legend>
        <div className="grid gap-4 sm:grid-cols-3">
          <SelectField
            label={RULE_LABEL.overdue}
            value={v.overdue.mode}
            options={modeOptions}
            onChange={(m) => set({ overdue: { ...v.overdue, mode: m as RuleMode } })}
          />
          <NumberField
            label="Days overdue (more than)"
            value={v.overdue.days}
            onChange={(n) => set({ overdue: { ...v.overdue, days: n } })}
            error={errors["value.overdue.days"]}
          />
          <TextField
            label="Ignore invoices under (KES)"
            inputMode="decimal"
            value={v.overdue.ignore_under}
            onChange={(s) => set({ overdue: { ...v.overdue, ignore_under: s } })}
            error={errors["value.overdue.ignore_under"]}
          />
          <SelectField
            label={RULE_LABEL.over_limit}
            value={v.over_limit.mode}
            options={modeOptions}
            onChange={(m) => set({ over_limit: { ...v.over_limit, mode: m as RuleMode } })}
          />
          <NumberField
            label="Percent of the limit (above)"
            value={v.over_limit.percent}
            onChange={(n) => set({ over_limit: { ...v.over_limit, percent: n } })}
            error={errors["value.over_limit.percent"]}
          />
          <span className="hidden sm:block" />
          <SelectField
            label={RULE_LABEL.bounced_cheque}
            value={v.bounced_cheque.mode}
            options={modeOptions}
            onChange={(m) => set({ bounced_cheque: { ...v.bounced_cheque, mode: m as RuleMode } })}
          />
          <NumberField
            label="Within the last (days)"
            value={v.bounced_cheque.days}
            onChange={(n) => set({ bounced_cheque: { ...v.bounced_cheque, days: n } })}
            error={errors["value.bounced_cheque.days"]}
          />
          <span className="hidden sm:block" />
          <SelectField
            label={RULE_LABEL.broken_promise}
            value={v.broken_promise.mode}
            options={modeOptions}
            onChange={(m) => set({ broken_promise: { mode: m as RuleMode } })}
          />
        </div>
        <p className="text-sm text-ink-subtle">
          Warn: a My Tasks notice and a flag, no status change. Hold: the customer is put on hold
          through the customer record, with the rule and the facts as the reason.
        </p>
      </fieldset>

      <fieldset className="flex flex-col gap-4">
        <legend className="mb-2 font-bold">Running and releasing</legend>
        <div className="grid gap-4 sm:grid-cols-3">
          <Field label="Run daily at (Nairobi)" error={errors["value.run_at"]}>
            {(p) => (
              <input
                {...p}
                type="time"
                className={inputClass}
                value={v.run_at}
                onChange={(e) => set({ run_at: e.target.value })}
              />
            )}
          </Field>
          <NumberField
            label="Grace after a person releases (days)"
            value={v.release_grace_days}
            onChange={(n) => set({ release_grace_days: n })}
            error={errors["value.release_grace_days"]}
            hint="Only a new fact holds again within it."
          />
          <SelectField
            label="Write-off VAT"
            value={v.write_off_vat}
            options={(["gross", "claim_relief"] as const).map((x) => ({
              value: x,
              label: VAT_LABEL[x],
            }))}
            onChange={(x) => set({ write_off_vat: x as CreditControlValue["write_off_vat"] })}
          />
          <NumberField
            label="VAT relief on age after (years)"
            value={v.relief_years ?? 3}
            onChange={(n) => set({ relief_years: n })}
            error={errors["value.relief_years"]}
            hint="Or sooner when the customer is insolvent, with evidence."
          />
        </div>
        <CheckboxField
          label="Release a hold the rules made once nothing fires"
          checked={v.release_when_clear}
          onChange={(b) => set({ release_when_clear: b })}
        />
        <CheckboxField
          label="A balance from another branch is confirmed by someone other than who asked"
          checked={v.balance_approver_must_differ ?? false}
          onChange={(b) => set({ balance_approver_must_differ: b })}
        />
        <TextField
          label="Cash refunds the head of branch approves, up to (KES)"
          inputMode="decimal"
          className="max-w-md"
          value={v.cash_refund_limit ?? ""}
          onChange={(s) => set({ cash_refund_limit: s.trim() || null })}
          error={errors["value.cash_refund_limit"]}
          hint="For one customer in a day. Leave empty and the director approves every refund."
        />
      </fieldset>

      <fieldset className="flex flex-col gap-4">
        <legend className="mb-2 font-bold">Suggested limit</legend>
        <div className="grid gap-4 sm:grid-cols-3">
          <NumberField
            label="Months looked at"
            value={v.suggested_limit.months}
            onChange={(n) => set({ suggested_limit: { ...v.suggested_limit, months: n } })}
            error={errors["value.suggested_limit.months"]}
          />
          <TextField
            label="Cover"
            inputMode="decimal"
            value={v.suggested_limit.cover}
            onChange={(s) => set({ suggested_limit: { ...v.suggested_limit, cover: s } })}
            error={errors["value.suggested_limit.cover"]}
            hint="1 to 3, such as 1.2"
          />
          <TextField
            label="Round up to (KES)"
            inputMode="decimal"
            value={v.suggested_limit.round_to}
            onChange={(s) => set({ suggested_limit: { ...v.suggested_limit, round_to: s } })}
            error={errors["value.suggested_limit.round_to"]}
          />
          <NumberField
            label="Slow payer: days past terms"
            value={v.suggested_limit.slow_days}
            onChange={(n) => set({ suggested_limit: { ...v.suggested_limit, slow_days: n } })}
            error={errors["value.suggested_limit.slow_days"]}
          />
          <NumberField
            label="Least months of history"
            value={v.suggested_limit.min_months}
            onChange={(n) => set({ suggested_limit: { ...v.suggested_limit, min_months: n } })}
            error={errors["value.suggested_limit.min_months"]}
          />
        </div>
      </fieldset>

      <fieldset className="flex flex-col gap-3">
        <legend className="mb-2 font-bold">Exempt customers</legend>
        {exempt.length > 0 && (
          <ul aria-label="Exempt customers" className="flex flex-col divide-y divide-line">
            {exempt.map((x, i) => (
              <li key={x.customer_id} className="flex flex-wrap items-center gap-3 py-2">
                <span className="min-w-0 flex-1 font-semibold">
                  <CustomerName id={x.customer_id} />
                </span>
                <span className="text-sm text-ink-subtle">{x.reason}</span>
                {errors[`value.exempt[${i}].reason`] && (
                  <span role="alert" className="text-sm text-danger">
                    {errors[`value.exempt[${i}].reason`]}
                  </span>
                )}
                <button
                  type="button"
                  className="btn btn-ghost px-3"
                  aria-label="Remove exemption"
                  onClick={() => set({ exempt: exempt.filter((_, j) => j !== i) })}
                >
                  <Trash2 aria-hidden className="size-4" />
                </button>
              </li>
            ))}
          </ul>
        )}
        <CustomerPicker value={picked} onChange={setPicked} />
        <TextField label="Why exempt" value={reason} onChange={setReason} />
        {addError && (
          <p role="alert" className="text-sm text-danger">
            {addError}
          </p>
        )}
        <div>
          <button type="button" className="btn btn-outline" onClick={add}>
            <Plus aria-hidden className="size-4" /> Add exemption
          </button>
        </div>
      </fieldset>
    </div>
  );
}

const SCREEN: SettingScreen<"credit"> = {
  kind: "credit",
  what: "credit control settings",
  View: CreditControlView,
  summary: (v) =>
    `${RULES.map((r) => `${RULE_LABEL[r].toLowerCase()} ${MODE_LABEL[v[r].mode].toLowerCase()}`).join(", ")}; runs ${v.run_at}; grace ${v.release_grace_days} days${
      v.exempt?.length ? `; ${v.exempt.length} exempt` : ""
    }`,
  Editor: CreditControlEditor,
  start: SAMPLE_CREDIT_CONTROL,
  validate: checkCreditControl,
  noneYet:
    "The credit rules don't run until settings are approved. Finance proposes them; the director approves them.",
};

export function CreditControlSettingsPage() {
  return (
    <SettingsFrame
      page="credit"
      title="Credit control"
      intro="What the daily credit rules do and when, who they leave alone, how a suggested limit is worked out, and how a write-off treats VAT. The numbers are samples until the director sets the real ones; they change only through a proposal someone else approves."
      sample={false}
    >
      <GovernedSetting screen={SCREEN} />
    </SettingsFrame>
  );
}
