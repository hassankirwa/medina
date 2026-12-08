//! Finance → Settings → Tax codes (design A4; plan `finance` phase 3): the tax codes documents
//! use (standard, zero-rated, exempt, withholding VAT), each with dated rates, so a document
//! takes the rate in force on its own date. Plus the KRA PIN and registered name printed on
//! documents. Governed: finance proposes, the director approves (ADR 0007). Every rate is a
//! sample until the accountant answers BD-05; nothing is hard-coded.

import { Plus, Receipt, Trash2 } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField, TextField } from "../../../components/Form";
import { Loading } from "../../products/ProductsShell";
import { useFinanceAccounts } from "../api";
import { FINANCE_ERROR } from "../finance";
import type { TaxCode, TaxValue } from "./api";
import { kindOf, SAMPLE_TAX, TAX_KIND_LABEL, validateTax, type TaxKind } from "./tax";
import { GovernedSetting, type SettingScreen, type ValueEditor } from "./GovernedSetting";
import { SettingsFrame } from "./SettingsFrame";

function rateText(c: TaxCode): string {
  if (kindOf(c) === "vat_exempt") return "No rate";
  return c.rates.map((r) => `${r.rate}% from ${r.valid_from}`).join("; ");
}

function TaxView({ value }: { value: TaxValue }) {
  return (
    <div className="flex flex-col gap-4">
      <div className="overflow-x-auto">
        <table className="w-full text-left text-sm">
          <caption className="sr-only">Tax codes</caption>
          <thead className="text-ink-subtle">
            <tr>
              <th scope="col" className="py-2 pr-4 font-semibold">
                Code
              </th>
              <th scope="col" className="py-2 pr-4 font-semibold">
                Kind
              </th>
              <th scope="col" className="py-2 pr-4 font-semibold">
                Rates
              </th>
              <th scope="col" className="py-2 font-semibold">
                Posts to
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {value.codes.map((c) => (
              <tr key={c.code}>
                <td className="py-2 pr-4">
                  <span className="font-mono font-semibold">{c.code}</span> · {c.name}
                </td>
                <td className="py-2 pr-4">{TAX_KIND_LABEL[kindOf(c)] ?? c.kind}</td>
                <td className="py-2 pr-4">{rateText(c)}</td>
                <td className="py-2 font-mono">
                  {c.account_code ?? "—"}
                  {c.input_account_code ? ` (input ${c.input_account_code})` : ""}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <dl className="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-[auto_1fr]">
        <dt className="font-semibold text-ink-subtle">KRA PIN</dt>
        <dd className="font-mono">{value.kra_pin ?? "Not set"}</dd>
        <dt className="font-semibold text-ink-subtle">Registered name</dt>
        <dd>{value.registered_name ?? "Not set"}</dd>
      </dl>
    </div>
  );
}

function TaxEditor({ value, onChange, errors }: ValueEditor<"tax">) {
  const chart = useFinanceAccounts();
  if (chart.isPending) return <Loading label="Loading accounts…" />;
  if (chart.error) return <ErrorNotice error={chart.error} friendly={FINANCE_ERROR} />;
  const taxAccounts = chart.data
    .filter((a) => a.active && a.kind === "tax")
    .map((a) => ({ value: a.code, label: `${a.code} · ${a.name}` }));

  const setCode = (i: number, next: TaxCode) =>
    onChange({ ...value, codes: value.codes.map((c, j) => (j === i ? next : c)) });
  const setKind = (i: number, c: TaxCode, kind: TaxKind) =>
    setCode(i, {
      ...c,
      kind,
      rates:
        kind === "vat_exempt"
          ? []
          : c.rates.length
            ? c.rates
            : [{ rate: kind === "vat_zero" ? "0" : "", valid_from: "" }],
      account_code: kind === "vat_exempt" ? null : c.account_code,
      input_account_code: kind === "vat_standard" ? c.input_account_code : null,
    });

  return (
    <div className="flex flex-col gap-5">
      {errors["value.codes"] && (
        <p role="alert" className="text-sm text-danger">
          {errors["value.codes"]}
        </p>
      )}
      <ol className="flex flex-col gap-4">
        {value.codes.map((c, i) => {
          const at = (f: string) => errors[`value.codes[${i}].${f}`];
          const kind = kindOf(c);
          return (
            <li key={i} className="rounded-card border border-line p-4">
              <fieldset className="flex flex-col gap-3">
                <legend className="sr-only">Tax code {i + 1}</legend>
                <div className="grid gap-3 sm:grid-cols-3">
                  <TextField
                    label="Code"
                    value={c.code}
                    onChange={(v) => setCode(i, { ...c, code: v.toUpperCase() })}
                    error={at("code")}
                    hint="Upper-case letters, digits, _ -"
                  />
                  <TextField
                    label="Name"
                    value={c.name}
                    onChange={(v) => setCode(i, { ...c, name: v })}
                    error={at("name")}
                  />
                  <SelectField
                    label="Kind"
                    value={kind}
                    options={(Object.keys(TAX_KIND_LABEL) as TaxKind[]).map((k) => ({
                      value: k,
                      label: TAX_KIND_LABEL[k],
                    }))}
                    onChange={(v) => setKind(i, c, v as TaxKind)}
                    error={at("kind")}
                  />
                </div>
                {kind !== "vat_exempt" && (
                  <div className="grid gap-3 sm:grid-cols-2">
                    <SelectField
                      label={
                        kind === "withholding_vat" ? "VAT withheld account" : "VAT output account"
                      }
                      value={c.account_code ?? ""}
                      placeholder="Choose…"
                      options={taxAccounts}
                      onChange={(v) => setCode(i, { ...c, account_code: v || null })}
                      error={at("account_code")}
                    />
                    {kind === "vat_standard" && (
                      <SelectField
                        label="VAT input account (purchases)"
                        value={c.input_account_code ?? ""}
                        placeholder="None"
                        options={taxAccounts}
                        onChange={(v) => setCode(i, { ...c, input_account_code: v || null })}
                        error={at("input_account_code")}
                      />
                    )}
                  </div>
                )}
                {kind !== "vat_exempt" && (
                  <fieldset className="flex flex-col gap-2">
                    <legend className="text-sm font-semibold text-ink">Rates, oldest first</legend>
                    {at("rates") && <p className="text-sm text-danger">{at("rates")}</p>}
                    {c.rates.map((r, j) => {
                      const ra = (f: string) => errors[`value.codes[${i}].rates[${j}].${f}`];
                      const setRate = (next: typeof r) =>
                        setCode(i, { ...c, rates: c.rates.map((x, k) => (k === j ? next : x)) });
                      return (
                        <div
                          key={j}
                          className="grid gap-3 sm:grid-cols-[1fr_1fr_auto] sm:items-start"
                        >
                          <TextField
                            label={`Rate ${j + 1} (%)`}
                            inputMode="decimal"
                            value={r.rate}
                            onChange={(v) => setRate({ ...r, rate: v })}
                            error={ra("rate")}
                          />
                          <TextField
                            label={`Rate ${j + 1} from`}
                            placeholder="YYYY-MM-DD"
                            value={r.valid_from}
                            onChange={(v) => setRate({ ...r, valid_from: v })}
                            error={ra("valid_from")}
                            hint="Documents dated from this day use it."
                          />
                          <button
                            type="button"
                            className="btn btn-outline sm:mt-7"
                            disabled={c.rates.length === 1}
                            onClick={() =>
                              setCode(i, { ...c, rates: c.rates.filter((_, k) => k !== j) })
                            }
                          >
                            <Trash2 aria-hidden className="size-4" />
                            <span className="sr-only sm:not-sr-only">Remove rate {j + 1}</span>
                          </button>
                        </div>
                      );
                    })}
                    <button
                      type="button"
                      className="btn btn-outline self-start"
                      onClick={() =>
                        setCode(i, { ...c, rates: [...c.rates, { rate: "", valid_from: "" }] })
                      }
                    >
                      <Plus aria-hidden className="size-4" /> Add a dated rate
                    </button>
                  </fieldset>
                )}
                <button
                  type="button"
                  className="btn btn-danger-outline self-start"
                  disabled={value.codes.length === 1}
                  onClick={() =>
                    onChange({ ...value, codes: value.codes.filter((_, j) => j !== i) })
                  }
                >
                  <Trash2 aria-hidden className="size-4" /> Remove {c.code || "this code"}
                </button>
              </fieldset>
            </li>
          );
        })}
      </ol>
      <button
        type="button"
        className="btn btn-outline self-start"
        onClick={() =>
          onChange({
            ...value,
            codes: [
              ...value.codes,
              { code: "", name: "", kind: "vat_standard", rates: [{ rate: "", valid_from: "" }] },
            ],
          })
        }
      >
        <Plus aria-hidden className="size-4" /> Add a tax code
      </button>
      <div className="grid gap-3 sm:grid-cols-2">
        <TextField
          label="KRA PIN"
          value={value.kra_pin ?? ""}
          onChange={(v) => onChange({ ...value, kra_pin: v.toUpperCase() || null })}
          error={errors["value.kra_pin"]}
          hint="A letter, 9 digits and a letter. Printed on invoices."
        />
        <TextField
          label="Registered name"
          value={value.registered_name ?? ""}
          onChange={(v) => onChange({ ...value, registered_name: v || null })}
          error={errors["value.registered_name"]}
        />
      </div>
    </div>
  );
}

const SCREEN: SettingScreen<"tax"> = {
  kind: "tax",
  what: "tax settings",
  View: TaxView,
  summary: (v) =>
    v.codes
      .map((c) => {
        const now = c.rates.at(-1);
        return now ? `${c.code} ${now.rate}%` : `${c.code} exempt`;
      })
      .join(", "),
  Editor: TaxEditor,
  start: SAMPLE_TAX,
  validate: validateTax,
  noneYet:
    "Invoices, credit notes and bills can't be taxed until tax codes are approved. Finance proposes them; the director approves them.",
};

function Etims() {
  return (
    <section
      aria-labelledby="etims-heading"
      className="glass flex flex-col gap-2 px-5 py-5 sm:px-7"
    >
      <div className="flex items-center gap-2">
        <Receipt aria-hidden className="size-5 text-brand-600" />
        <h2 id="etims-heading" className="text-xl font-bold">
          KRA eTIMS
        </h2>
        <span className="chip bg-line/60 px-2.5 py-0.5 text-xs text-ink-muted">Not decided</span>
      </div>
      <p className="text-sm">
        Whether invoices must be sent to eTIMS waits for the accountant (BD-05). Until then, Medina
        doesn&apos;t send anything to KRA.
      </p>
    </section>
  );
}

export function TaxSettingsPage() {
  return (
    <SettingsFrame
      page="tax"
      title="Tax codes"
      intro="The tax codes invoices and bills use, each with its rates by date: a document uses the rate in force on its own date. They change only through a proposal that someone else approves."
    >
      <GovernedSetting screen={SCREEN} />
      <Etims />
    </SettingsFrame>
  );
}
