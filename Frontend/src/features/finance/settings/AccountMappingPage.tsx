//! Finance → Settings → Account mapping (design A3; plan `finance` phase 3): each of Medina's
//! accounts against the accounting package's code for it, which the journal export uses
//! (phase 9). Governed: finance proposes, the director approves (ADR 0007). Also where the
//! payment channels are shown: M-Pesa is read from statement files, never a live connection.

import { Smartphone } from "lucide-react";
import { Loading } from "../../products/ProductsShell";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { inputClass } from "../../../components/Form";
import { useFinanceAccounts } from "../api";
import { FINANCE_ERROR, type FinanceAccount } from "../finance";
import type { AccountMapping } from "./api";
import {
  GovernedSetting,
  type Errors,
  type SettingScreen,
  type ValueEditor,
} from "./GovernedSetting";
import { SettingsFrame } from "./SettingsFrame";

const PACKAGE_CODE = /^[A-Za-z0-9][A-Za-z0-9._\-/]{0,29}$/;

const KIND_LABEL: Record<string, string> = {
  bank: "Bank",
  cash: "Cash",
  mpesa: "M-Pesa",
  receivable: "Receivable",
  payable: "Payable",
  tax: "Tax",
  revenue: "Revenue",
  expense: "Expense",
};

function packageOf(v: AccountMapping, code: string): string {
  return v.accounts.find((a) => a.account_code === code)?.package_code ?? "";
}

function MappingView({ value }: { value: AccountMapping }) {
  const chart = useFinanceAccounts();
  const nameOf = (code: string) => chart.data?.find((a) => a.code === code)?.name;
  return (
    <div className="overflow-x-auto">
      <table className="w-full text-left text-sm">
        <caption className="sr-only">Medina accounts and their package codes</caption>
        <thead className="text-ink-subtle">
          <tr>
            <th scope="col" className="py-2 pr-4 font-semibold">
              Medina account
            </th>
            <th scope="col" className="py-2 font-semibold">
              Package code
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {value.accounts.map((a) => (
            <tr key={a.account_code}>
              <td className="py-2 pr-4">
                <span className="font-mono">{a.account_code}</span>
                {nameOf(a.account_code) ? ` · ${nameOf(a.account_code)}` : ""}
              </td>
              <td className="py-2 font-mono">{a.package_code}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function MappingEditor({ value, onChange, errors }: ValueEditor<"accounts">) {
  const chart = useFinanceAccounts();
  if (chart.isPending) return <Loading label="Loading accounts…" />;
  if (chart.error) return <ErrorNotice error={chart.error} friendly={FINANCE_ERROR} />;
  const accounts = chart.data.filter((a) => a.active);
  const set = (a: FinanceAccount, code: string) => {
    const others = value.accounts.filter((x) => x.account_code !== a.code);
    onChange({
      accounts: code.trim()
        ? [...others, { account_code: a.code, package_code: code }].sort((x, y) =>
            x.account_code.localeCompare(y.account_code),
          )
        : others,
    });
  };
  /* The API names rows by their place in the sent list. */
  const errorFor = (code: string) => {
    const i = value.accounts.findIndex((x) => x.account_code === code);
    return i < 0
      ? undefined
      : (errors[`value.accounts[${i}].package_code`] ??
          errors[`value.accounts[${i}].account_code`]);
  };
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-2 text-sm">
        Type the package&apos;s code beside each account. Leave it blank if the account has no code
        yet.
      </legend>
      {errors["value.accounts"] && (
        <p role="alert" className="text-sm text-danger">
          {errors["value.accounts"]}
        </p>
      )}
      <ul className="flex flex-col divide-y divide-line">
        {accounts.map((a) => {
          const id = `pkg-${a.code}`;
          const error = errorFor(a.code);
          return (
            <li key={a.id} className="grid gap-2 py-2 sm:grid-cols-[1fr_14rem] sm:items-center">
              <label htmlFor={id} className="text-sm">
                <span className="font-mono font-semibold">{a.code}</span> · {a.name}{" "}
                <span className="text-ink-subtle">({KIND_LABEL[a.kind] ?? a.kind})</span>
              </label>
              <div>
                <input
                  id={id}
                  className={inputClass}
                  value={packageOf(value, a.code)}
                  maxLength={30}
                  aria-invalid={error ? true : undefined}
                  aria-describedby={error ? `${id}-error` : undefined}
                  onChange={(e) => set(a, e.target.value)}
                />
                {error && (
                  <p id={`${id}-error`} className="mt-1 text-sm text-danger">
                    {error}
                  </p>
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </fieldset>
  );
}

function validate(v: AccountMapping): Errors {
  const e: Errors = {};
  if (v.accounts.length === 0) e["value.accounts"] = "Give at least one account its package code.";
  v.accounts.forEach((a, i) => {
    if (!PACKAGE_CODE.test(a.package_code.trim()))
      e[`value.accounts[${i}].package_code`] =
        "Letters, digits and . _ - /, starting with a letter or digit, at most 30.";
  });
  return e;
}

const SCREEN: SettingScreen<"accounts"> = {
  kind: "accounts",
  what: "account mapping",
  View: MappingView,
  summary: (v) =>
    `${v.accounts.length} account${v.accounts.length === 1 ? "" : "s"} mapped: ${v.accounts
      .slice(0, 4)
      .map((a) => `${a.account_code} → ${a.package_code}`)
      .join(", ")}${v.accounts.length > 4 ? ", …" : ""}`,
  Editor: MappingEditor,
  start: { accounts: [] },
  validate,
  noneYet:
    "The journal export needs every account it uses mapped. Finance proposes the codes; the director approves them.",
};

function PaymentChannels() {
  return (
    <section
      aria-labelledby="channels-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="channels-heading" className="text-xl font-bold">
        Payment channels
      </h2>
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div className="flex items-start gap-3">
          <Smartphone aria-hidden className="mt-0.5 size-5 shrink-0 text-brand-600" />
          <div>
            <p className="font-semibold text-ink">M-Pesa paybill</p>
            <p id="mpesa-why" className="text-sm">
              Not connected. Finance imports the paybill statement file and matches it to invoices.
              A live connection isn&apos;t part of this release.
            </p>
          </div>
        </div>
        <button type="button" className="btn btn-outline" disabled aria-describedby="mpesa-why">
          Connect
        </button>
      </div>
    </section>
  );
}

export function AccountMappingPage() {
  return (
    <SettingsFrame
      page="accounts"
      title="Account mapping"
      intro="Medina's accounts against the accounting package's codes, for the journal export. They change only through a proposal that someone else approves, and every version is kept."
    >
      <GovernedSetting screen={SCREEN} />
      <PaymentChannels />
    </SettingsFrame>
  );
}
