//! Settings → Branch payments (plan `finance-revision` F1; owner, 24 Dec 2026): each selling
//! branch's own Safaricom till and Gulf account under the shared paybill 985050. Every branch
//! starts with dummy (DEMO) numbers; its head or manager sets the real ones, with a reason.
//! A payment goes only to its branch's own account.

import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { CheckboxField, TextField } from "../../../components/Form";
import { Dialog } from "../../../components/Dialog";
import { Spinner } from "../../../components/Spinner";
import { useCurrentMe } from "../../me/MeContext";
import { NoAccess } from "../../products/ProductsShell";
import { SettingsShell } from "../SettingsShell";
import {
  branchPaymentsAccess,
  useBranchPaymentHistory,
  useBranchPaymentSettings,
  useUpdateBranchPayment,
  type BranchPaymentSetting,
} from "./api";

const KIND_LABEL: Record<string, string> = {
  mpesa_till: "M-Pesa till",
  gulf_bank: "Gulf account",
};

function fieldErrors(error: unknown): Record<string, string> {
  const fields = (error as { fields?: { field: string; message: string }[] } | null)?.fields ?? [];
  return Object.fromEntries(fields.map((f) => [f.field, f.message]));
}

function EditDialog({ row, onClose }: { row: BranchPaymentSetting; onClose: () => void }) {
  const update = useUpdateBranchPayment();
  const [label, setLabel] = useState(row.label);
  const [number, setNumber] = useState(row.number);
  const [startDate, setStartDate] = useState(row.start_date);
  const [active, setActive] = useState(row.active);
  const [reason, setReason] = useState("");
  const errors = fieldErrors(update.error);
  const save = () =>
    update.mutate(
      {
        branchId: row.branch_id,
        kind: row.kind,
        body: {
          expected_version: row.version,
          label: label !== row.label ? label : null,
          number: number !== row.number ? number : null,
          start_date: startDate !== row.start_date ? startDate : null,
          active: active !== row.active ? active : null,
          reason,
        },
      },
      { onSuccess: onClose },
    );
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`${row.branch_name} · ${KIND_LABEL[row.kind] ?? row.kind}`}
    >
      <div className="flex flex-col gap-3">
        <p className="text-sm text-ink-subtle">
          Check every digit twice: a wrong number sends customers' money to a stranger.
          {row.kind === "gulf_bank" &&
            " Paybill 985050 is shared by every Gulf African Bank customer, so the account number is what sends the money to this branch."}
        </p>
        <TextField label="Name staff see" value={label} onChange={setLabel} error={errors.label} />
        <TextField
          label={row.kind === "gulf_bank" ? "Account number" : "Till number"}
          inputMode="numeric"
          value={number}
          onChange={setNumber}
          error={errors.number}
        />
        <TextField
          label="Takes payments from"
          hint="YYYY-MM-DD"
          value={startDate}
          onChange={setStartDate}
          error={errors.start_date}
        />
        <CheckboxField label="Open for payments" checked={active} onChange={setActive} />
        <TextField label="Why" value={reason} onChange={setReason} error={errors.reason} required />
        {update.error && !Object.keys(errors).length && <ErrorNotice error={update.error} />}
        <button
          type="button"
          className="btn btn-primary"
          disabled={update.isPending}
          onClick={save}
        >
          Save
        </button>
      </div>
    </Dialog>
  );
}

export function BranchPaymentsPage() {
  const me = useCurrentMe();
  const access = branchPaymentsAccess(me);
  const accounts = useBranchPaymentSettings(access.read);
  const history = useBranchPaymentHistory(access.read);
  const [editing, setEditing] = useState<BranchPaymentSetting | null>(null);
  return (
    <SettingsShell section="payments" crumbs={[{ label: "Branch payments" }]}>
      {!access.read ? (
        <NoAccess what="branch payment accounts" />
      ) : (
        <div className="mx-auto flex max-w-5xl flex-col gap-6">
          <header>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Branch payments</h1>
            <p className="mt-1">
              Each branch's own M-Pesa till and Gulf account. Customers pay into their branch's
              account only. Each branch starts with dummy numbers marked DEMO; the branch's head or
              manager puts in the real ones.
            </p>
          </header>
          {accounts.isPending ? (
            <Spinner className="size-6" />
          ) : accounts.error ? (
            <ErrorNotice error={accounts.error} />
          ) : (
            <div className="overflow-x-auto rounded-card border border-line bg-surface">
              <table className="w-full text-left text-sm" data-testid="branch-accounts">
                <caption className="sr-only">Each branch's till and Gulf account</caption>
                <thead className="text-ink-subtle">
                  <tr>
                    {["Branch", "Account", "What the customer enters", "Status", ""].map((h) => (
                      <th key={h} scope="col" className="px-4 py-2 font-semibold">
                        {h}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {accounts.data.map((a) => (
                    <tr key={`${a.branch_id}-${a.kind}`}>
                      <td className="px-4 py-2">{a.branch_name}</td>
                      <td className="px-4 py-2">
                        {a.label}
                        <span className="block text-xs text-ink-subtle">
                          {KIND_LABEL[a.kind] ?? a.kind}
                        </span>
                      </td>
                      <td className="px-4 py-2 font-mono">{a.instructions}</td>
                      <td className="px-4 py-2">
                        {!a.active ? (
                          "Closed"
                        ) : a.demo ? (
                          <span className="font-semibold text-warning">
                            DEMO – cannot receive money
                          </span>
                        ) : (
                          "Taking payments"
                        )}
                      </td>
                      <td className="px-4 py-2 text-right">
                        {a.editable && (
                          <button
                            type="button"
                            className="btn btn-secondary"
                            aria-label={`Edit ${a.branch_name} ${KIND_LABEL[a.kind] ?? a.kind}`}
                            onClick={() => setEditing(a)}
                          >
                            Edit
                          </button>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <section aria-labelledby="payments-history">
            <h2 id="payments-history" className="text-lg font-bold">
              Changes
            </h2>
            {history.data && history.data.length === 0 && (
              <p className="text-sm text-ink-subtle">No changes yet.</p>
            )}
            <ul className="mt-2 flex flex-col gap-2 text-sm" data-testid="branch-accounts-history">
              {history.data?.map((h) => (
                <li key={`${h.changed_at}-${h.kind}-${h.field}`}>
                  <span className="font-semibold">{h.branch_name}</span> ·{" "}
                  {KIND_LABEL[h.kind] ?? h.kind} {h.field.replace("_", " ")}: {h.old_value ?? "—"} →{" "}
                  {h.new_value ?? "—"}
                  <span className="text-ink-subtle">
                    {" "}
                    ({h.reason}, {h.changed_by_name ?? "someone"})
                  </span>
                </li>
              ))}
            </ul>
          </section>
          {editing && <EditDialog row={editing} onClose={() => setEditing(null)} />}
        </div>
      )}
    </SettingsShell>
  );
}
