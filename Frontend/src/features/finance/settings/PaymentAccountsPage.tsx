//! Finance → Settings → Branch payment accounts (plan `finance-revision` F1, section 5.3):
//! each branch's own Safaricom till and its own Gulf African Bank account under the shared
//! paybill 985050. Governed: finance proposes, someone else approves, because a wrong number
//! sends customers' money to a stranger. A value starting DEMO cannot receive money.

import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { inputClass } from "../../../components/Form";
import { Loading } from "../../products/ProductsShell";
import { FINANCE_ERROR } from "../finance";
import { useFinanceSettings, type PaymentAccountsValue, type PaymentAccountValue } from "./api";
import {
  GovernedSetting,
  type Errors,
  type SettingScreen,
  type ValueEditor,
} from "./GovernedSetting";
import { SettingsFrame } from "./SettingsFrame";

const KIND_LABEL: Record<string, string> = {
  mpesa_till: "M-Pesa till",
  gulf_bank: "Gulf account",
};

const isDemo = (a: PaymentAccountValue) => a.number.startsWith("DEMO");

function instructions(a: PaymentAccountValue): string {
  return a.kind === "gulf_bank" && a.paybill
    ? `Paybill ${a.paybill}, account ${a.number}`
    : `Till ${a.number}`;
}

function useBranchName() {
  const branches = useQuery<Schemas["BranchDto"][], ApiError>({
    queryKey: ["branches"],
    queryFn: () => call(api.GET("/api/v1/branches")),
    staleTime: 300_000,
  });
  return (id: string) => branches.data?.find((b) => b.id === id)?.name ?? "Unknown branch";
}

function AccountsView({ value }: { value: PaymentAccountsValue }) {
  const branchName = useBranchName();
  if (value.accounts.length === 0)
    return <p className="text-sm text-ink-subtle">No branch takes M-Pesa or bank payments.</p>;
  return (
    <div className="overflow-x-auto">
      <table className="w-full text-left text-sm">
        <caption className="sr-only">Each branch's till and Gulf account</caption>
        <thead className="text-ink-subtle">
          <tr>
            {["Branch", "Account", "What the customer enters", "From", "Status"].map((h) => (
              <th key={h} scope="col" className="py-2 pr-4 font-semibold">
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {value.accounts.map((a) => (
            <tr key={`${a.branch_id}-${a.kind}`}>
              <td className="py-2 pr-4">{branchName(a.branch_id)}</td>
              <td className="py-2 pr-4">
                {a.label}
                <span className="block text-xs text-ink-subtle">
                  {KIND_LABEL[a.kind] ?? a.kind}
                </span>
              </td>
              <td className="py-2 pr-4 font-mono">{instructions(a)}</td>
              <td className="py-2 pr-4">{a.start_date}</td>
              <td className="py-2">
                {!a.active ? (
                  "Closed"
                ) : isDemo(a) ? (
                  <span className="font-semibold text-warning">DEMO – cannot receive money</span>
                ) : (
                  "Taking payments"
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function AccountsEditor({ value, onChange, errors }: ValueEditor<"payments">) {
  const branchName = useBranchName();
  const set = (i: number, patch: Partial<PaymentAccountValue>) =>
    onChange({
      accounts: value.accounts.map((a, j) => (j === i ? { ...a, ...patch } : a)),
    });
  return (
    <div className="flex flex-col gap-3">
      <p className="text-sm text-ink-subtle">
        Check every digit twice. Paybill 985050 is shared by every Gulf African Bank customer, so
        the account number is what sends the money to the right branch.
      </p>
      {value.accounts.map((a, i) => {
        const at = (f: string) => errors[`value.accounts[${i}].${f}`];
        return (
          <fieldset
            key={`${a.branch_id}-${a.kind}`}
            className="grid gap-2 rounded-control border border-line p-3 sm:grid-cols-4"
          >
            <legend className="px-1 text-sm font-semibold">
              {branchName(a.branch_id)} · {KIND_LABEL[a.kind] ?? a.kind}
            </legend>
            <label className="flex flex-col gap-1 text-sm">
              Name staff see
              <input
                className={clsx(inputClass, at("label") && "border-danger")}
                value={a.label}
                onChange={(e) => set(i, { label: e.target.value })}
              />
              {at("label") && <span className="text-danger">{at("label")}</span>}
            </label>
            <label className="flex flex-col gap-1 text-sm">
              {a.kind === "gulf_bank" ? "Account number" : "Till number"}
              <input
                className={clsx(inputClass, at("number") && "border-danger")}
                value={a.number}
                inputMode="numeric"
                onChange={(e) => set(i, { number: e.target.value.trim() })}
              />
              {at("number") && <span className="text-danger">{at("number")}</span>}
            </label>
            <label className="flex flex-col gap-1 text-sm">
              Takes payments from
              <input
                type="date"
                className={clsx(inputClass, at("start_date") && "border-danger")}
                value={a.start_date}
                onChange={(e) => set(i, { start_date: e.target.value })}
              />
              {at("start_date") && <span className="text-danger">{at("start_date")}</span>}
            </label>
            <label className="flex items-center gap-2 text-sm">
              <input
                type="checkbox"
                checked={a.active}
                onChange={(e) => set(i, { active: e.target.checked })}
              />
              Active
            </label>
          </fieldset>
        );
      })}
    </div>
  );
}

function check(v: PaymentAccountsValue): Errors {
  const e: Errors = {};
  v.accounts.forEach((a, i) => {
    const at = (f: string) => `value.accounts[${i}].${f}`;
    if (!a.label.trim()) e[at("label")] = "Give it a name.";
    const digits = a.kind === "gulf_bank" ? /^\d{6,20}$/ : /^\d{5,7}$/;
    if (!digits.test(a.number) && !/^DEMO[A-Z0-9-]{0,26}$/.test(a.number))
      e[at("number")] =
        a.kind === "gulf_bank" ? "6 to 20 digits." : "A till number is 5 to 7 digits.";
    if (!/^\d{4}-\d{2}-\d{2}$/.test(a.start_date)) e[at("start_date")] = "Pick a date.";
  });
  return e;
}

function screen(start: PaymentAccountsValue): SettingScreen<"payments"> {
  return {
    kind: "payments",
    what: "branch payment accounts",
    View: AccountsView,
    summary: (v) => {
      const demo = v.accounts.filter(isDemo).length;
      return `${v.accounts.length} accounts${demo ? `, ${demo} demo` : ""}`;
    },
    Editor: AccountsEditor,
    start,
    validate: check,
    noneYet:
      "No branch takes M-Pesa or bank payments until these are approved. Finance proposes them; someone else approves.",
  };
}

export function PaymentAccountsPage() {
  const settings = useFinanceSettings("payments");
  return (
    <SettingsFrame
      page="payments"
      title="Branch payment accounts"
      intro="Each branch's own M-Pesa till and Gulf account. A payment goes only to its branch's account; a branch without one cannot take that kind of payment. A change needs a second person's approval."
      sample={false}
    >
      {settings.isPending ? (
        <Loading label="Loading accounts…" />
      ) : settings.error ? (
        <ErrorNotice error={settings.error} friendly={FINANCE_ERROR} />
      ) : (
        <GovernedSetting screen={screen(settings.data.sample ?? { accounts: [] })} />
      )}
    </SettingsFrame>
  );
}
