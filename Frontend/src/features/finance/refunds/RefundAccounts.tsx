//! The customer's M-Pesa numbers and bank accounts for refunds: saved by whoever may ask for
//! one, checked with the customer by finance or the director, never by who saved it.

import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField, TextField } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading } from "../../products/ProductsShell";
import { Problem, ReasonDialog } from "../dailyClose/parts";
import { useProblems } from "../dailyClose/problems";
import {
  REFUND_ERROR,
  REFUND_METHOD,
  refundAccess,
  useAddRefundAccount,
  useRefundAccounts,
  useSettleRefundAccount,
  type RefundAccount,
} from "./api";

const BLANK = { kind: "mpesa", number: "", bank: "", holder: "" };

export function AddRefundAccount({
  customerId,
  onSaved,
}: {
  customerId: string;
  onSaved?: (a: RefundAccount) => void;
}) {
  const add = useAddRefundAccount(customerId);
  const idem = useIdempotencyKey();
  const [f, setF] = useState(BLANK);
  const { fields } = useProblems(add.error);
  const set = (k: keyof typeof BLANK) => (v: string) => setF((was) => ({ ...was, [k]: v }));
  const bank = f.kind === "bank";
  const save = () =>
    add.mutate(
      {
        body: {
          kind: bank ? "bank" : "mpesa",
          number: f.number.trim(),
          bank_name: bank ? f.bank.trim() || null : null,
          holder_name: f.holder.trim(),
        },
        idem: idem.key(),
      },
      {
        onSuccess: (a) => {
          setF(BLANK);
          onSaved?.(a);
        },
        onSettled: idem.renew,
      },
    );
  return (
    <div
      role="group"
      aria-label="Save a number or account"
      className="grid items-start gap-3 sm:grid-cols-2"
    >
      <SelectField
        label="Kind"
        value={f.kind}
        onChange={set("kind")}
        options={[
          { value: "mpesa", label: "M-Pesa number" },
          { value: "bank", label: "Bank account" },
        ]}
        error={fields.kind}
      />
      {bank && (
        <TextField label="Bank" value={f.bank} onChange={set("bank")} error={fields.bank_name} />
      )}
      <TextField
        label={bank ? "Account number" : "M-Pesa number"}
        value={f.number}
        onChange={set("number")}
        inputMode={bank ? "text" : "numeric"}
        error={fields.number}
      />
      <TextField
        label="Name it is registered in"
        value={f.holder}
        onChange={set("holder")}
        error={fields.holder_name}
      />
      <div className="flex flex-col gap-3 sm:col-span-2">
        <Problem
          error={add.error}
          shown={["kind", "bank_name", "number", "holder_name"]}
          friendly={REFUND_ERROR}
        />
        <button
          type="button"
          className="btn btn-outline self-start"
          disabled={
            add.isPending || !f.number.trim() || !f.holder.trim() || (bank && !f.bank.trim())
          }
          onClick={save}
        >
          Save for this customer
        </button>
      </div>
    </div>
  );
}

function AccountRow({ a }: { a: RefundAccount }) {
  const me = useCurrentMe();
  const access = refundAccess(me);
  const settle = useSettleRefundAccount();
  const idem = useIdempotencyKey();
  const [asking, setAsking] = useState<"check" | "retire" | null>(null);
  const decides = access.manage || access.approve;
  const mine = a.added_by_id === me.user_id;
  const open = (step: "check" | "retire") => {
    settle.reset();
    setAsking(step);
  };
  return (
    <li
      data-testid="refund-account"
      className="flex flex-wrap items-center justify-between gap-3 py-2"
    >
      <span className="min-w-0">
        <span className="font-semibold">
          {REFUND_METHOD[a.kind]} {a.number}
        </span>
        {a.bank_name && ` · ${a.bank_name}`} · {a.holder_name}
        <span className="block text-xs text-ink-subtle">
          {a.contact_name ? `${a.contact_name}'s number on file. ` : ""}
          Saved by {a.added_by_name}, {formatDateTime(a.added_at)}
        </span>
        {a.checked_at ? (
          <span className="block text-xs text-success">
            Checked by {a.checked_by_name}: {a.check_note}
          </span>
        ) : (
          <span className="block text-xs font-semibold text-warning">
            Not checked yet: refunds wait until someone confirms it with the customer
          </span>
        )}
      </span>
      <span className="flex flex-wrap gap-2">
        {!a.checked_at && decides && !mine && (
          <button type="button" className="btn btn-outline" onClick={() => open("check")}>
            Mark checked
          </button>
        )}
        {(access.manage || mine) && (
          <button type="button" className="btn btn-ghost" onClick={() => open("retire")}>
            Stop using
          </button>
        )}
      </span>
      {asking && (
        <ReasonDialog
          title={asking === "check" ? `Check ${a.number}` : `Stop using ${a.number}`}
          description={
            asking === "check"
              ? "Confirm it with the customer, on a number you already know is theirs."
              : "No new refund goes to it. Past refunds still show it."
          }
          label={asking === "check" ? "How did you check it?" : "Reason"}
          field={asking === "check" ? "note" : "reason"}
          action={asking === "check" ? "It is the customer's" : "Stop using it"}
          friendly={REFUND_ERROR}
          pending={settle.isPending}
          error={settle.error}
          onClose={() => setAsking(null)}
          onSave={(text) =>
            settle.mutate(
              { account: a, step: asking, text, idem: idem.key() },
              { onSuccess: () => setAsking(null), onSettled: idem.renew },
            )
          }
        />
      )}
    </li>
  );
}

/** The panel on the customer's page. */
export function RefundAccountsPanel({ customerId }: { customerId: string }) {
  const access = refundAccess(useCurrentMe());
  const accounts = useRefundAccounts(customerId, access.read);
  if (!access.read) return null;
  const used = accounts.data?.filter((a) => !a.retired_at) ?? [];
  return (
    <section
      aria-labelledby="refund-accounts"
      className="glass flex flex-col gap-3 px-5 py-4 sm:px-7"
    >
      <h3 id="refund-accounts" className="text-base font-bold">
        Where refunds go
      </h3>
      {accounts.isPending ? (
        <Loading />
      ) : accounts.error ? (
        <ErrorNotice error={accounts.error} friendly={REFUND_ERROR} />
      ) : used.length === 0 ? (
        <p className="text-sm text-ink-subtle">No number or account is saved yet.</p>
      ) : (
        <ul className="flex flex-col divide-y divide-line text-sm">
          {used.map((a) => (
            <AccountRow key={a.id} a={a} />
          ))}
        </ul>
      )}
      {access.request && (
        <details>
          <summary className="cursor-pointer text-sm font-semibold">
            Add a number or account
          </summary>
          <div className="mt-3">
            <AddRefundAccount customerId={customerId} />
          </div>
        </details>
      )}
    </section>
  );
}
