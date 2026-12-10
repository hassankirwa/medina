//! Finance → Bills → one bill (design P2; plan `finance` phase 4.2): each line matched three
//! ways (ordered, received, billed) on quantity and price, a decision on every difference, the
//! Accounting panel with the entry it posts, and the next step: post, submit for approval,
//! approve or send back, cancel. Free goods are shown at zero and never billed.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { CheckCircle2, Save, Send, Undo2, XCircle } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { orderNumber, receiptNumber } from "../../procurement/labels";
import { Facts, Loading } from "../../products/ProductsShell";
import { formatDateTime } from "../../products/labels";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { useFinanceSettings } from "../settings/api";
import {
  useBill,
  useStepBill,
  useUpdateBill,
  type Bill,
  type BillLine,
  type BillStep,
  type LineDecision,
} from "./api";
import {
  BILL_ERROR,
  BILL_STATUS_LABEL,
  BILL_STATUS_TONE,
  DECISION_LABEL,
  MATCH_LABEL,
  MATCH_TONE,
  billAccess,
  billLabel,
  lineDiffers,
  lineProblem,
} from "./bills";
import { Pill } from "./Pill";

interface LineForm {
  quantity: string;
  unit_price: string;
  tax_code: string;
  decision: LineDecision | "";
  decision_note: string;
}

const formOf = (l: BillLine): LineForm => ({
  quantity: String(l.quantity),
  unit_price: l.unit_price,
  tax_code: l.tax_code,
  decision: l.decision ?? "",
  decision_note: l.decision_note ?? "",
});

export function BillPage({ billId }: { billId: string }) {
  const bill = useBill(billId);
  const crumbs = [
    { label: "Bills", to: "/finance/bills" },
    { label: bill.data ? billLabel(bill.data) : "Bill" },
  ];
  return (
    <FinanceShell tab="bills" crumbs={crumbs}>
      {bill.isPending ? (
        <Loading />
      ) : bill.error ? (
        <ErrorNotice error={bill.error} friendly={BILL_ERROR} />
      ) : (
        <BillView key={bill.data.version} bill={bill.data} />
      )}
    </FinanceShell>
  );
}

function BillView({ bill: b }: { bill: Bill }) {
  const me = useCurrentMe();
  const access = billAccess(me);
  const editable = access.manage && b.status === "draft";
  const [forms, setForms] = useState<Record<number, LineForm>>(() =>
    Object.fromEntries(b.lines.map((l) => [l.line_no, formOf(l)])),
  );
  const [errors, setErrors] = useState<Record<string, string>>({});
  const update = useUpdateBill();
  const dirty = b.lines.some((l) => JSON.stringify(forms[l.line_no]) !== JSON.stringify(formOf(l)));

  const save = () => {
    const edits = b.lines
      .filter((l) => JSON.stringify(forms[l.line_no]) !== JSON.stringify(formOf(l)))
      .map((l) => {
        const f = forms[l.line_no]!;
        return {
          line_no: l.line_no,
          quantity: /^\d+$/.test(f.quantity.trim()) ? Number.parseInt(f.quantity, 10) : -1,
          unit_price: f.unit_price.trim(),
          tax_code: f.tax_code,
          decision: f.decision || null,
          decision_note: f.decision_note.trim() || null,
        };
      });
    update.mutate(
      { id: b.id, expected_version: b.version, lines: edits },
      {
        onSuccess: () => setErrors({}),
        onError: (err) => {
          if (err.code !== "VALIDATION_FAILED") return;
          // The API names lines by their place in the request; show them by line number.
          const byLine: Record<string, string> = {};
          for (const [field, message] of Object.entries(fieldErrors(err.fields))) {
            const m = /^lines\[(\d+)\]\.(.+)$/.exec(field);
            const edit = m ? edits[Number.parseInt(m[1]!, 10)] : undefined;
            byLine[edit ? `${edit.line_no}.${m![2]}` : field] = message;
          }
          setErrors(byLine);
        },
      },
    );
  };

  return (
    <div className="flex min-w-0 flex-col gap-5">
      <header className="flex flex-wrap items-center gap-2">
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">{billLabel(b)}</h1>
        <Pill tone={BILL_STATUS_TONE[b.status]}>{BILL_STATUS_LABEL[b.status]}</Pill>
        <Pill tone={MATCH_TONE[b.match_status]}>{MATCH_LABEL[b.match_status]}</Pill>
      </header>

      <section aria-labelledby="bill-heading" className="glass px-5 py-5 sm:px-7">
        <h2 id="bill-heading" className="sr-only">
          Bill details
        </h2>
        <Facts
          rows={[
            ["Supplier", `${b.supplier_name} (${b.supplier_code})`],
            ["Supplier invoice", b.supplier_invoice],
            ["Invoice date", formatDate(b.bill_date)],
            ["Due", formatDate(b.due_date)],
            ["Site", b.branch_name],
            ["Total", `KES ${amount(b.total)} (VAT ${amount(b.tax_total)})`],
            ...(b.balance_due != null
              ? ([["Still owed", `KES ${amount(b.balance_due)}`]] as Array<[string, string]>)
              : []),
          ]}
        />
      </section>

      <section
        aria-labelledby="lines-heading"
        className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
      >
        <h2 id="lines-heading" className="text-xl font-bold">
          Lines: ordered, received, billed
        </h2>
        <p className="text-sm text-ink-subtle">
          A line that differs from its receipt on quantity or price needs a decision. Free goods are
          shown at zero and never billed.
        </p>
        <LinesTable
          bill={b}
          editable={editable}
          forms={forms}
          errors={errors}
          onChange={(n, f) => setForms({ ...forms, [n]: f })}
        />
        {editable && (
          <div className="flex flex-wrap items-center gap-3">
            <button
              type="button"
              className="btn btn-outline"
              disabled={!dirty || update.isPending}
              onClick={save}
            >
              {update.isPending ? (
                <Spinner className="size-5" />
              ) : (
                <Save aria-hidden className="size-5" />
              )}
              Save changes
            </button>
            {dirty && <span className="text-sm text-warning">Unsaved changes</span>}
          </div>
        )}
        <ErrorNotice
          error={update.error?.code === "VALIDATION_FAILED" ? null : update.error}
          friendly={BILL_ERROR}
        />
      </section>

      <AccountingPanel bill={b} />
      <Actions bill={b} dirty={dirty} />
      <History bill={b} />
    </div>
  );
}

function LinesTable({
  bill: b,
  editable,
  forms,
  errors,
  onChange,
}: {
  bill: Bill;
  editable: boolean;
  forms: Record<number, LineForm>;
  errors: Record<string, string>;
  onChange: (lineNo: number, f: LineForm) => void;
}) {
  const tax = useFinanceSettings("tax", editable);
  const codes = (tax.data?.effective?.value.codes ?? []).filter(
    (c) => c.kind !== "withholding_vat",
  );
  const th = "px-3 py-2";
  const num = "px-3 py-2.5 text-right tabular-nums";
  const small = `${inputClass} min-h-10 w-28 text-right`;
  return (
    <div className="overflow-x-auto rounded-control border border-line bg-white">
      <table className="w-full min-w-[64rem] border-collapse text-sm">
        <caption className="sr-only">Bill lines matched to their order and receipt</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            <th scope="col" className={th}>
              Item
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Ordered
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Received
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Billed
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Order / received price
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Billed price
            </th>
            <th scope="col" className={th}>
              Tax
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Amount
            </th>
          </tr>
        </thead>
        {b.lines.map((l) => {
          const f = forms[l.line_no] ?? formOf(l);
          const err = (k: string) => errors[`${l.line_no}.${k}`];
          const problem = lineProblem(l);
          const name = `line ${l.line_no}`;
          return (
            <tbody key={l.line_no} className="border-t border-line">
              <tr className={clsx("align-top", lineDiffers(l) && "bg-warning-50/40")}>
                <td className="px-3 py-2.5">
                  <span className="font-semibold">{l.sku_name}</span>
                  <span className="block text-xs text-ink-subtle">
                    {l.unit_code} · {orderNumber(l.order_number)} line {l.order_line_no} ·{" "}
                    {receiptNumber(l.receipt_number)}
                  </span>
                </td>
                <td className={num}>{l.ordered_quantity}</td>
                <td className={num}>
                  {l.received_quantity}
                  {l.bonus_quantity > 0 && (
                    <span className="block text-xs text-ink-subtle">
                      +{l.bonus_quantity} free at 0.00
                    </span>
                  )}
                </td>
                <td className={clsx(num, l.quantity_differs && "font-bold text-warning")}>
                  {editable ? (
                    <input
                      aria-label={`Billed quantity, ${name}`}
                      className={small}
                      inputMode="numeric"
                      value={f.quantity}
                      onChange={(e) => onChange(l.line_no, { ...f, quantity: e.target.value })}
                    />
                  ) : (
                    l.quantity
                  )}
                  {err("quantity") && <span className="block text-danger">{err("quantity")}</span>}
                </td>
                <td className={num}>
                  {amount(l.order_price)}
                  <span className="block text-xs text-ink-subtle">
                    {amount(l.receipt_price)} received
                  </span>
                </td>
                <td className={clsx(num, l.price_differs && "font-bold text-warning")}>
                  {editable ? (
                    <input
                      aria-label={`Billed price, ${name}`}
                      className={small}
                      inputMode="decimal"
                      value={f.unit_price}
                      onChange={(e) => onChange(l.line_no, { ...f, unit_price: e.target.value })}
                    />
                  ) : (
                    l.unit_price
                  )}
                  {err("unit_price") && (
                    <span className="block text-danger">{err("unit_price")}</span>
                  )}
                </td>
                <td className="px-3 py-2.5">
                  {editable && codes.length ? (
                    <select
                      aria-label={`Tax code, ${name}`}
                      className={`${inputClass} min-h-10 w-24`}
                      value={f.tax_code}
                      onChange={(e) => onChange(l.line_no, { ...f, tax_code: e.target.value })}
                    >
                      {codes.map((c) => (
                        <option key={c.code} value={c.code}>
                          {c.code}
                        </option>
                      ))}
                    </select>
                  ) : (
                    l.tax_code
                  )}
                  {err("tax_code") && <span className="block text-danger">{err("tax_code")}</span>}
                </td>
                <td className={num}>{amount(l.amount)}</td>
              </tr>
              {lineDiffers(l) && (
                <tr className="bg-warning-50/40">
                  <td colSpan={8} className="px-3 pb-3">
                    <p className="text-sm font-semibold text-warning">
                      {[
                        l.quantity_differs &&
                          `Billed ${l.quantity}, received ${l.received_quantity}.`,
                        l.price_differs &&
                          `Billed ${l.unit_price}, received at ${amount(l.receipt_price)}.`,
                      ]
                        .filter(Boolean)
                        .join(" ")}{" "}
                      {problem ? `${problem}.` : ""}
                    </p>
                    {editable ? (
                      <div className="mt-2 grid gap-3 sm:grid-cols-2">
                        <Field label={`Decision, ${name}`} error={err("decision")}>
                          {(p) => (
                            <select
                              {...p}
                              className={inputClass}
                              value={f.decision}
                              onChange={(e) =>
                                onChange(l.line_no, {
                                  ...f,
                                  decision: e.target.value as LineDecision | "",
                                })
                              }
                            >
                              <option value="">Choose…</option>
                              {(Object.keys(DECISION_LABEL) as LineDecision[]).map((d) => (
                                <option key={d} value={d}>
                                  {DECISION_LABEL[d]}
                                </option>
                              ))}
                            </select>
                          )}
                        </Field>
                        <Field
                          label={`Note, ${name}`}
                          error={err("decision_note")}
                          hint="Required to hold or dispute."
                        >
                          {(p) => (
                            <input
                              {...p}
                              className={inputClass}
                              maxLength={500}
                              value={f.decision_note}
                              onChange={(e) =>
                                onChange(l.line_no, { ...f, decision_note: e.target.value })
                              }
                            />
                          )}
                        </Field>
                      </div>
                    ) : (
                      l.decision && (
                        <p className="mt-1 text-sm">
                          Decision: {DECISION_LABEL[l.decision]}
                          {l.decision_note ? ` · “${l.decision_note}”` : ""}
                        </p>
                      )
                    )}
                  </td>
                </tr>
              )}
            </tbody>
          );
        })}
      </table>
    </div>
  );
}

function AccountingPanel({ bill: b }: { bill: Bill }) {
  return (
    <section
      aria-labelledby="accounting-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="accounting-heading" className="text-xl font-bold">
        Accounting
      </h2>
      {b.entry_id ? (
        <p>
          Posted to Purchases as{" "}
          <Link
            to="/finance/journals/$entryId"
            params={{ entryId: b.entry_id }}
            className="font-semibold"
          >
            {b.entry_code}
          </Link>
          {b.posted_by_name && b.posted_at
            ? ` by ${b.posted_by_name}, ${formatDateTime(b.posted_at)}`
            : ""}
          .
        </p>
      ) : b.preview ? (
        <>
          <p className="text-sm text-ink-subtle">What posting this bill would record today.</p>
          <div className="overflow-x-auto rounded-control border border-line bg-white">
            <table className="w-full min-w-[28rem] text-sm">
              <caption className="sr-only">Entry preview</caption>
              <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
                <tr className="text-left">
                  <th scope="col" className="px-3 py-2">
                    Account
                  </th>
                  <th scope="col" className="px-3 py-2 text-right">
                    Debit
                  </th>
                  <th scope="col" className="px-3 py-2 text-right">
                    Credit
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y divide-line">
                {b.preview.map((l, i) => (
                  <tr key={i}>
                    <td className="px-3 py-2">
                      <span className="font-mono">{l.account_code}</span> {l.account_name}
                      {l.tax_code ? ` (${l.tax_code})` : ""}
                    </td>
                    <td className="px-3 py-2 text-right tabular-nums">
                      {l.side === "debit" ? amount(l.amount) : ""}
                    </td>
                    <td className="px-3 py-2 text-right tabular-nums">
                      {l.side === "credit" ? amount(l.amount) : ""}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      ) : (
        <p>
          {b.status === "cancelled"
            ? "Cancelled: nothing was posted."
            : "The entry appears once tax codes are approved and the lines have amounts."}
        </p>
      )}
    </section>
  );
}

function Actions({ bill: b, dirty }: { bill: Bill; dirty: boolean }) {
  const me = useCurrentMe();
  const access = billAccess(me);
  const step = useStepBill();
  const keys = {
    submit: useIdempotencyKey(),
    approve: useIdempotencyKey(),
    reject: useIdempotencyKey(),
    post: useIdempotencyKey(),
    cancel: useIdempotencyKey(),
  };
  const [comment, setComment] = useState("");
  const [commentError, setCommentError] = useState<string | null>(null);
  const maker =
    b.created_by === me.user_id || b.updated_by === me.user_id || b.submitted_by === me.user_id;
  const ready = b.match_status === "matched" || b.match_status === "resolved";

  const run = (s: BillStep) => {
    if ((s === "reject" || s === "cancel") && !comment.trim()) {
      setCommentError(s === "reject" ? "Say why you send it back." : "Say why you cancel it.");
      return;
    }
    setCommentError(null);
    const k = keys[s];
    step.mutate(
      { id: b.id, step: s, expected_version: b.version, comment: comment.trim(), key: k.key() },
      {
        onSuccess: () => k.renew(),
        onError: (err) => err.status >= 400 && err.status < 500 && k.renew(),
      },
    );
  };
  const busy = (s: BillStep) => step.isPending && step.variables?.step === s;
  const icon = (s: BillStep, Icon: typeof Send) =>
    busy(s) ? <Spinner className="size-5" /> : <Icon aria-hidden className="size-5" />;

  const canPost =
    access.manage &&
    ((b.status === "draft" && !b.needs_approval) || b.status === "approved") &&
    b.approved_by !== me.user_id;
  const canSubmit = access.manage && b.status === "draft" && b.needs_approval;
  const canDecide = access.approve && b.status === "awaiting_approval";
  const canCancel = access.manage && ["draft", "awaiting_approval", "approved"].includes(b.status);
  if (!canPost && !canSubmit && !canDecide && !canCancel) return null;

  return (
    <section
      aria-labelledby="actions-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="actions-heading" className="text-xl font-bold">
        Next step
      </h2>
      {dirty && <p className="text-sm text-warning">Save your changes first.</p>}
      {!ready && b.status === "draft" && (
        <p className="text-sm">
          {b.match_status === "undecided"
            ? "Decide every line that differs from its receipt, then save."
            : "A line is held or disputed. The bill can't post until that is settled."}
        </p>
      )}
      {canDecide && maker && (
        <p className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          You made this bill. Someone else with finance approval must decide it.
        </p>
      )}
      {(canDecide || canCancel) && (
        <Field
          label="Comment"
          hint="Required to send back or cancel."
          error={commentError ?? undefined}
        >
          {(p) => (
            <textarea
              {...p}
              maxLength={1000}
              className={`${inputClass} min-h-20 py-2`}
              value={comment}
              onChange={(e) => setComment(e.target.value)}
            />
          )}
        </Field>
      )}
      <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap">
        {canPost && (
          <button
            type="button"
            className="btn btn-primary"
            disabled={dirty || !ready || step.isPending}
            onClick={() => run("post")}
          >
            {icon("post", CheckCircle2)} Post bill
          </button>
        )}
        {canSubmit && (
          <button
            type="button"
            className="btn btn-primary"
            disabled={dirty || !ready || step.isPending}
            onClick={() => run("submit")}
          >
            {icon("submit", Send)} Submit for approval
          </button>
        )}
        {canDecide && (
          <>
            <button
              type="button"
              className="btn btn-primary"
              disabled={maker || step.isPending}
              onClick={() => run("approve")}
            >
              {icon("approve", CheckCircle2)} Approve
            </button>
            <button
              type="button"
              className="btn btn-danger-outline"
              disabled={maker || step.isPending}
              onClick={() => run("reject")}
            >
              {icon("reject", Undo2)} Send back
            </button>
          </>
        )}
        {canCancel && (
          <button
            type="button"
            className="btn btn-danger-outline"
            disabled={step.isPending}
            onClick={() => run("cancel")}
          >
            {icon("cancel", XCircle)} Cancel bill
          </button>
        )}
      </div>
      <ErrorNotice error={step.error} friendly={BILL_ERROR} />
    </section>
  );
}

function History({ bill: b }: { bill: Bill }) {
  const rows: Array<[string, string]> = [
    ["Entered", `${b.created_by_name}, ${formatDateTime(b.created_at)}`],
  ];
  if (b.updated_at !== b.created_at)
    rows.push(["Last edited", `${b.updated_by_name}, ${formatDateTime(b.updated_at)}`]);
  if (b.submitted_by_name && b.submitted_at)
    rows.push(["Submitted", `${b.submitted_by_name}, ${formatDateTime(b.submitted_at)}`]);
  if (b.approved_by_name && b.approved_at)
    rows.push(["Approved", `${b.approved_by_name}, ${formatDateTime(b.approved_at)}`]);
  if (b.decision_comment) rows.push(["Approver's comment", `“${b.decision_comment}”`]);
  if (b.cancelled_by_name && b.cancelled_at)
    rows.push([
      "Cancelled",
      `${b.cancelled_by_name}, ${formatDateTime(b.cancelled_at)}: “${b.cancel_reason ?? ""}”`,
    ]);
  return (
    <section aria-labelledby="history-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="history-heading" className="mb-3 text-xl font-bold">
        History
      </h2>
      <Facts rows={rows} />
    </section>
  );
}
