//! Finance → Credit control → Write-offs (design F12; plan `finance` phase 8.9, rule 5): the
//! list, the request (one customer's open invoices, each amount at most the balance due, a
//! reason and up to 5 files of evidence), and the write-off itself with its Accounting panel,
//! the director's decision (never the maker's, who sees why) with "also block the customer",
//! and reversal with a reason. A posted write-off is never edited: it is undone by reversal.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { CheckCircle2, Download, FilePlus2, Paperclip, Undo2, XCircle } from "lucide-react";
import { useRef, useState } from "react";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { CheckboxField, Field, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { customerAccess } from "../../customers/labels";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { CustomerPicker, type PickedCustomer } from "../receipts/CustomerPicker";
import { AccountingPanel } from "../receipts/parts";
import { text } from "../receipts/payments";
import { useCustomerOpen } from "../receipts/paymentsApi";
import { CreditNav } from "./CreditNav";
import { VatReliefPanel } from "./VatReliefPanel";
import {
  useBlockCustomer,
  useCreateWriteOff,
  useDownloadEvidence,
  useStepWriteOff,
  useUploadEvidence,
  useWriteOff,
  useWriteOffs,
} from "./creditApi";
import {
  CREDIT_ERROR,
  EVIDENCE_MAX_FILES,
  WRITE_OFF_STATUSES,
  WRITE_OFF_STATUS_LABEL,
  WRITE_OFF_STATUS_TONE,
  checkWriteOff,
  cleanMoney,
  creditControlAccess,
  evidenceProblem,
  hasErrors,
  isWriteOffStatus,
  reliefLive,
  writeOffDecision,
  writeOffTotal,
  type WriteOff,
  type WriteOffErrors,
  type WriteOffLineForm,
  type WriteOffStatus,
} from "./creditControl";

const num = "px-3 py-2 text-right tabular-nums whitespace-nowrap";

export function WriteOffPill({ status }: { status: WriteOffStatus }) {
  return <Pill tone={WRITE_OFF_STATUS_TONE[status]}>{WRITE_OFF_STATUS_LABEL[status]}</Pill>;
}

// ------------------------------------------------------------------- list

export function WriteOffsPage({ status }: { status?: string }) {
  const access = creditControlAccess(useCurrentMe());
  const navigate = useNavigate();
  const filter = isWriteOffStatus(status) ? status : undefined;
  const list = useWriteOffs({ status: filter }, access.read);
  const items = list.data?.items ?? [];
  return (
    <FinanceShell tab="credit" crumbs={[{ label: "Write-offs" }]}>
      {!access.read ? (
        <NoAccess what="write-offs" />
      ) : (
        <div className="mx-auto flex max-w-6xl flex-col gap-5">
          <CreditNav active="write-offs" />
          <header className="flex flex-wrap items-end justify-between gap-3">
            <div>
              <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Write-offs</h1>
              <p className="mt-1 text-ink-subtle">
                Bad debts finance asks to write off and the director decides. Posted to Adjustments:
                Dr 6100 Bad debts, Cr 1100 Receivables, matched to each invoice.
              </p>
            </div>
            {access.writeOff && (
              <Link to="/finance/write-offs/new" search={{}} className="btn btn-primary">
                <FilePlus2 aria-hidden className="size-5" /> Request write-off
              </Link>
            )}
          </header>
          <section
            aria-labelledby="write-offs-heading"
            className="glass flex flex-col gap-3 px-4 py-4 sm:px-7 sm:py-5"
          >
            <h2 id="write-offs-heading" className="sr-only">
              Write-offs
            </h2>
            <nav aria-label="Write-off status" className="flex flex-wrap gap-2">
              {[undefined, ...WRITE_OFF_STATUSES].map((s) => (
                <button
                  key={s ?? "all"}
                  type="button"
                  aria-pressed={filter === s}
                  className={clsx(
                    "chip px-3 py-1.5 text-sm font-semibold",
                    filter === s ? "bg-brand-600 text-white" : "bg-line/60 text-ink",
                  )}
                  onClick={() =>
                    void navigate({
                      to: "/finance/write-offs",
                      search: { status: s },
                      replace: true,
                    })
                  }
                >
                  {s ? WRITE_OFF_STATUS_LABEL[s] : "All"}
                </button>
              ))}
            </nav>
            {list.isPending ? (
              <Loading />
            ) : list.error ? (
              <ErrorNotice error={list.error} friendly={CREDIT_ERROR} />
            ) : items.length === 0 ? (
              <p>{filter ? "No write-offs with this status." : "No write-offs yet."}</p>
            ) : (
              <ul aria-label="Write-offs" className="flex flex-col divide-y divide-line">
                {items.map((w) => (
                  <li key={w.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 py-3">
                    <Link
                      to="/finance/write-offs/$writeOffId"
                      params={{ writeOffId: w.id }}
                      className="min-w-0 flex-1 font-semibold"
                    >
                      {w.code ?? "Write-off request"} · {w.customer_name}
                      <span className="block text-sm font-normal text-ink-subtle">
                        {w.lines.map((l) => l.document).join(", ")} · {w.requested_by_name},{" "}
                        {formatDate(w.requested_at.slice(0, 10))}
                      </span>
                    </Link>
                    <span className="font-bold tabular-nums">KES {amount(w.amount)}</span>
                    <WriteOffPill status={w.status} />
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>
      )}
    </FinanceShell>
  );
}

// ------------------------------------------------------------------- request

export function NewWriteOffPage({ customer: preset }: { customer?: string }) {
  const access = creditControlAccess(useCurrentMe());
  const navigate = useNavigate();
  const [customer, setCustomer] = useState<PickedCustomer | null>(null);
  const customerId = customer?.id ?? preset ?? null;
  const open = useCustomerOpen(customerId);
  const [picked, setPicked] = useState<Record<string, { on: boolean; amount: string }>>({});
  const [reason, setReason] = useState("");
  const [files, setFiles] = useState<File[]>([]);
  const [errors, setErrors] = useState<WriteOffErrors>({ amounts: {} });
  const [uploadErrors, setUploadErrors] = useState<string[]>([]);
  const create = useCreateWriteOff();
  const upload = useUploadEvidence();
  const idem = useIdempotencyKey();
  const fileInput = useRef<HTMLInputElement>(null);

  const lines: WriteOffLineForm[] = (open.data?.invoices ?? []).map((i) => ({
    line_id: i.line_id,
    document: i.document,
    balance_due: i.balance_due,
    picked: picked[i.line_id]?.on ?? false,
    amount: picked[i.line_id]?.amount ?? i.balance_due,
  }));
  const total = text(writeOffTotal(lines));
  const busy = create.isPending || upload.isPending;

  const submit = async () => {
    const found = checkWriteOff({ customer: !!customerId, lines, reason, files });
    setErrors(found);
    if (hasErrors(found)) return;
    create.mutate(
      {
        key: idem.key(),
        body: {
          customer_id: customerId!,
          reason: reason.trim(),
          lines: lines
            .filter((l) => l.picked)
            .map((l) => ({ line_id: l.line_id, amount: cleanMoney(l.amount) })),
        },
      },
      {
        onSuccess: async (w) => {
          idem.renew();
          const failed: string[] = [];
          for (const file of files) {
            try {
              await upload.mutateAsync({ id: w.id, file });
            } catch (e) {
              failed.push(`${file.name}: ${(e as Error).message}`);
            }
          }
          if (failed.length) {
            setUploadErrors(failed);
            return;
          }
          void navigate({ to: "/finance/write-offs/$writeOffId", params: { writeOffId: w.id } });
        },
        onError: (err) => err.status >= 400 && err.status < 500 && idem.renew(),
      },
    );
  };

  return (
    <FinanceShell
      tab="credit"
      crumbs={[{ label: "Write-offs", to: "/finance/write-offs" }, { label: "Request" }]}
    >
      {!access.writeOff ? (
        <NoAccess what="write-off requests" />
      ) : (
        <div className="mx-auto flex max-w-4xl flex-col gap-5">
          <CreditNav active="write-offs" />
          <header>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Request a write-off
            </h1>
            <p className="mt-1 text-ink-subtle">
              Open invoices of one customer, each up to its balance due. The director approves it;
              it posts then, numbered WO-YYYY-NNNNN.
            </p>
          </header>
          <section className="glass flex flex-col gap-4 px-5 py-5 sm:px-7" aria-label="Request">
            <CustomerPicker
              value={customer}
              onChange={(c) => {
                setCustomer(c);
                setPicked({});
              }}
              error={errors.customer}
            />
            {customerId &&
              (open.isPending ? (
                <Loading label="Loading open invoices…" />
              ) : open.error ? (
                <ErrorNotice error={open.error} friendly={CREDIT_ERROR} />
              ) : lines.length === 0 ? (
                <p>This customer has no open invoices.</p>
              ) : (
                <fieldset className="flex min-w-0 flex-col gap-2">
                  <legend className="font-bold">Open invoices</legend>
                  <div className="relative overflow-x-auto rounded-control border border-line">
                    <table className="w-full min-w-[30rem] border-collapse text-sm">
                      <caption className="sr-only">Open invoices to write off</caption>
                      <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
                        <tr className="text-left">
                          <th scope="col" className="px-3 py-2">
                            Invoice
                          </th>
                          <th scope="col" className={num}>
                            Balance due
                          </th>
                          <th scope="col" className={num}>
                            Write off
                          </th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-line">
                        {lines.map((l) => (
                          <tr key={l.line_id}>
                            <th scope="row" className="px-3 py-2 text-left font-normal">
                              <label className="flex items-center gap-2">
                                <input
                                  type="checkbox"
                                  className="size-5 accent-brand-600"
                                  checked={l.picked}
                                  onChange={(e) =>
                                    setPicked((p) => ({
                                      ...p,
                                      [l.line_id]: { on: e.target.checked, amount: l.amount },
                                    }))
                                  }
                                />
                                <span className="font-semibold">{l.document}</span>
                              </label>
                            </th>
                            <td className={num}>{amount(l.balance_due)}</td>
                            <td className={num}>
                              <input
                                aria-label={`Write off from ${l.document}`}
                                inputMode="decimal"
                                disabled={!l.picked}
                                aria-invalid={errors.amounts[l.line_id] ? true : undefined}
                                className={clsx(inputClass, "min-h-9 w-32 text-right")}
                                value={l.amount}
                                onChange={(e) =>
                                  setPicked((p) => ({
                                    ...p,
                                    [l.line_id]: { on: true, amount: e.target.value },
                                  }))
                                }
                              />
                              {errors.amounts[l.line_id] && (
                                <span role="alert" className="block text-xs text-danger">
                                  {errors.amounts[l.line_id]}
                                </span>
                              )}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                  {errors.lines && (
                    <p role="alert" className="text-sm text-danger">
                      {errors.lines}
                    </p>
                  )}
                  <p className="text-right font-bold tabular-nums">Total KES {amount(total)}</p>
                </fieldset>
              ))}
            <Field label="Reason (required)" error={errors.reason}>
              {(p) => (
                <textarea
                  {...p}
                  maxLength={1000}
                  className={clsx(inputClass, "min-h-24 py-2")}
                  value={reason}
                  onChange={(e) => setReason(e.target.value)}
                />
              )}
            </Field>
            <Field
              label="Evidence"
              hint={`Up to ${EVIDENCE_MAX_FILES} files: PDF, JPG or PNG, 10 MB each. Demand letters, call logs, photos.`}
              error={errors.evidence}
            >
              {(p) => (
                <input
                  {...p}
                  ref={fileInput}
                  type="file"
                  multiple
                  accept="application/pdf,image/jpeg,image/png,.pdf,.jpg,.jpeg,.png"
                  className="text-sm"
                  onChange={(e) => setFiles([...files, ...Array.from(e.target.files ?? [])])}
                />
              )}
            </Field>
            {files.length > 0 && (
              <ul aria-label="Evidence to upload" className="flex flex-col gap-1 text-sm">
                {files.map((f, i) => (
                  <li key={`${f.name}-${i}`} className="flex min-w-0 flex-wrap items-center gap-2">
                    <Paperclip aria-hidden className="size-4" /> {f.name}
                    {evidenceProblem(f) && (
                      <span className="text-danger"> · {evidenceProblem(f)}</span>
                    )}
                    <button
                      type="button"
                      className="btn btn-ghost min-h-9 px-2 text-sm"
                      onClick={() => {
                        setFiles(files.filter((_, j) => j !== i));
                        if (fileInput.current) fileInput.current.value = "";
                      }}
                    >
                      Remove
                    </button>
                  </li>
                ))}
              </ul>
            )}
            <ErrorNotice error={create.error} friendly={CREDIT_ERROR} />
            {uploadErrors.length > 0 && create.data && (
              <div
                role="alert"
                className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning"
              >
                <p className="font-semibold">
                  The request was saved, but some evidence did not upload:
                </p>
                <ul className="list-disc pl-5">
                  {uploadErrors.map((e) => (
                    <li key={e}>{e}</li>
                  ))}
                </ul>
                <Link
                  to="/finance/write-offs/$writeOffId"
                  params={{ writeOffId: create.data.id }}
                  className="font-semibold"
                >
                  Open the write-off to add it again
                </Link>
              </div>
            )}
            <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
              <Link to="/finance/write-offs" search={{}} className="btn btn-outline">
                Cancel
              </Link>
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy || !!create.data}
                onClick={() => void submit()}
              >
                {busy && <Spinner className="size-5" />} Send for approval
              </button>
            </div>
          </section>
        </div>
      )}
    </FinanceShell>
  );
}

// ------------------------------------------------------------------- one write-off

export function WriteOffPage({ writeOffId }: { writeOffId: string }) {
  const access = creditControlAccess(useCurrentMe());
  const w = useWriteOff(access.read ? writeOffId : "");
  const title = w.data
    ? `${w.data.code ?? "Write-off request"} · ${w.data.customer_name}`
    : "Write-off";
  return (
    <FinanceShell
      tab="credit"
      crumbs={[
        { label: "Write-offs", to: "/finance/write-offs" },
        { label: w.data?.code ?? "Request" },
      ]}
    >
      {!access.read ? (
        <NoAccess what="write-offs" />
      ) : w.isPending ? (
        <Loading />
      ) : w.error ? (
        <ErrorNotice error={w.error} friendly={CREDIT_ERROR} />
      ) : (
        <div className="mx-auto flex max-w-5xl flex-col gap-5">
          <CreditNav active="write-offs" />
          <header className="flex flex-wrap items-center gap-3">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">{title}</h1>
            <WriteOffPill status={w.data.status} />
          </header>
          <Steps w={w.data} />
          <Detail w={w.data} onReload={() => void w.refetch()} />
        </div>
      )}
    </FinanceShell>
  );
}

function Steps({ w }: { w: WriteOff }) {
  const steps = [
    { label: "Requested", done: true },
    {
      label: "Awaiting approval",
      done: w.status !== "requested",
      current: w.status === "requested",
    },
    {
      label:
        w.status === "rejected" ? "Rejected" : w.status === "withdrawn" ? "Withdrawn" : "Posted",
      done: w.status === "posted" || w.status === "reversed",
      current: w.status === "rejected" || w.status === "withdrawn",
    },
    { label: "Matched to the invoices", done: w.status === "posted" || w.status === "reversed" },
  ];
  return (
    <ol aria-label="Progress" className="flex flex-wrap gap-2 text-sm">
      {steps.map((s, i) => (
        <li
          key={s.label}
          aria-current={s.current ? "step" : undefined}
          className={clsx(
            "chip px-3 py-1",
            s.done
              ? "bg-success-50 text-success"
              : s.current
                ? "bg-warning-50 text-warning"
                : "bg-line/60 text-ink-muted",
          )}
        >
          {s.done ? "✓ " : `${i + 1} `}
          {s.label}
        </li>
      ))}
    </ol>
  );
}

function Detail({ w, onReload }: { w: WriteOff; onReload: () => void }) {
  const me = useCurrentMe();
  const access = creditControlAccess(me);
  const download = useDownloadEvidence(w.id);
  const upload = useUploadEvidence();
  const [uploadError, setUploadError] = useState<string | null>(null);
  const [reversing, setReversing] = useState(false);
  const step = useStepWriteOff();
  const withdrawKey = useIdempotencyKey();
  const canDecideView = access.approve || w.requested_by === me.user_id;
  // Lives here, not in the decision: the decision is gone once the write-off posts.
  const block = useBlockCustomer();

  return (
    <>
      <section
        aria-labelledby="request-heading"
        className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
      >
        <h2 id="request-heading" className="text-xl font-bold">
          Request
        </h2>
        <div className="relative overflow-x-auto rounded-control border border-line">
          <table className="w-full min-w-[28rem] border-collapse text-sm">
            <caption className="sr-only">Invoices written off</caption>
            <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
              <tr className="text-left">
                <th scope="col" className="px-3 py-2">
                  Invoice
                </th>
                <th scope="col" className={num}>
                  Balance due now
                </th>
                <th scope="col" className={num}>
                  Write off
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {w.lines.map((l) => (
                <tr key={l.line_id}>
                  <th scope="row" className="px-3 py-2 text-left font-semibold">
                    {l.document}
                  </th>
                  <td className={num}>{l.balance_due != null ? amount(l.balance_due) : "—"}</td>
                  <td className={clsx(num, "font-bold")}>{amount(l.amount)}</td>
                </tr>
              ))}
            </tbody>
            <tfoot>
              <tr>
                <th scope="row" colSpan={2} className="px-3 py-2 text-right">
                  Total
                </th>
                <td className={clsx(num, "font-bold")}>KES {amount(w.amount)}</td>
              </tr>
            </tfoot>
          </table>
        </div>
        <dl className="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-2">
          <div>
            <dt className="text-ink-subtle">Reason</dt>
            <dd className="font-semibold">{w.reason}</dd>
          </div>
          <div>
            <dt className="text-ink-subtle">Requested by</dt>
            <dd className="font-semibold">
              {w.requested_by === me.user_id ? "You" : w.requested_by_name},{" "}
              {formatDateTime(w.requested_at)}
            </dd>
          </div>
          <div>
            <dt className="text-ink-subtle">Customer</dt>
            <dd className="font-semibold">
              <Link to="/finance/credit/$customerId" params={{ customerId: w.customer_id }}>
                {w.customer_name} · {w.customer_code}
              </Link>
            </dd>
          </div>
          {w.decided_at && (
            <div>
              <dt className="text-ink-subtle">Decided</dt>
              <dd className="font-semibold">
                {WRITE_OFF_STATUS_LABEL[w.status === "reversed" ? "posted" : w.status]} by{" "}
                {w.decided_by_name}, {formatDateTime(w.decided_at)}
                {w.decision_comment ? ` · “${w.decision_comment}”` : ""}
              </dd>
            </div>
          )}
          {w.reversed_at && (
            <div>
              <dt className="text-ink-subtle">Reversed</dt>
              <dd className="font-semibold">
                {formatDateTime(w.reversed_at)} · “{w.reverse_reason}”
              </dd>
            </div>
          )}
        </dl>
      </section>

      <section
        aria-labelledby="evidence-heading"
        className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
      >
        <h2 id="evidence-heading" className="text-xl font-bold">
          Evidence
        </h2>
        {w.evidence.length === 0 ? (
          <p className="text-sm text-ink-subtle">No evidence attached.</p>
        ) : (
          <ul aria-label="Evidence" className="flex flex-col divide-y divide-line text-sm">
            {w.evidence.map((ev) => (
              <li key={ev.id} className="flex flex-wrap items-center gap-2 py-2">
                <Paperclip aria-hidden className="size-4" />
                <span className="min-w-0 flex-1 font-semibold">{ev.file_name}</span>
                <span className="text-ink-subtle">
                  {ev.uploaded_by_name}, {formatDateTime(ev.uploaded_at)}
                </span>
                <button
                  type="button"
                  className="btn btn-ghost min-h-9 px-2"
                  aria-label={`Download ${ev.file_name}`}
                  onClick={() => download.mutate(ev)}
                >
                  <Download aria-hidden className="size-4" />
                </button>
              </li>
            ))}
          </ul>
        )}
        {access.writeOff &&
          (w.status === "requested" || w.status === "posted") &&
          w.evidence.length < EVIDENCE_MAX_FILES && (
            <Field
              label="Add evidence"
              error={uploadError ?? undefined}
              hint="PDF, JPG or PNG, 10 MB each."
            >
              {(p) => (
                <input
                  {...p}
                  type="file"
                  accept="application/pdf,image/jpeg,image/png,.pdf,.jpg,.jpeg,.png"
                  className="text-sm"
                  disabled={upload.isPending}
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    e.target.value = "";
                    if (!file) return;
                    const bad = evidenceProblem(file);
                    setUploadError(bad);
                    if (!bad) upload.mutate({ id: w.id, file });
                  }}
                />
              )}
            </Field>
          )}
        <ErrorNotice error={upload.error ?? download.error} friendly={CREDIT_ERROR} />
      </section>

      <AccountingPanel
        open
        status={
          w.status === "requested"
            ? "Will post"
            : w.status === "posted"
              ? "Posted"
              : w.status === "reversed"
                ? "Reversed"
                : "Not posted"
        }
        facts={[
          ["Journal", "Adjustments (ADJ)"],
          ["Posting date", w.write_off_date ? formatDate(w.write_off_date) : "On approval"],
        ]}
        lines={[
          {
            account: "6100 Bad debts",
            partner: w.customer_name,
            note: null,
            debit: w.amount,
            credit: null,
          },
          ...w.lines.map((l) => ({
            account: "1100 Receivables control",
            partner: w.customer_name,
            note: `matched to ${l.document}`,
            debit: null,
            credit: l.amount,
          })),
        ]}
      />
      {w.entry_id && (
        <p className="text-sm">
          Posted as{" "}
          <Link
            to="/finance/journals/$entryId"
            params={{ entryId: w.entry_id }}
            className="font-semibold"
          >
            the write-off entry
          </Link>
          {w.reversal_entry_id && (
            <>
              ; reversed by{" "}
              <Link
                to="/finance/journals/$entryId"
                params={{ entryId: w.reversal_entry_id }}
                className="font-semibold"
              >
                its reversal
              </Link>
            </>
          )}
          .
        </p>
      )}

      <VatReliefPanel w={w} />

      {w.status === "requested" && canDecideView && (
        <Decision w={w} onReload={onReload} block={block} />
      )}
      <BlockResult block={block} />

      {access.writeOff && (w.status === "requested" || w.status === "posted") && (
        <section
          aria-label="Finance actions"
          className="flex flex-col gap-2 sm:flex-row sm:justify-end"
        >
          {w.status === "requested" && w.requested_by === me.user_id && (
            <button
              type="button"
              className="btn btn-danger-outline"
              disabled={step.isPending}
              onClick={() =>
                step.mutate(
                  {
                    id: w.id,
                    step: "withdraw",
                    expected_version: w.version,
                    key: withdrawKey.key(),
                  },
                  {
                    onSuccess: () => withdrawKey.renew(),
                    onError: (e) => e.status >= 400 && e.status < 500 && withdrawKey.renew(),
                  },
                )
              }
            >
              <XCircle aria-hidden className="size-5" /> Withdraw
            </button>
          )}
          {w.status === "posted" && (
            <button
              type="button"
              className="btn btn-danger-outline"
              disabled={w.relief.some((r) => reliefLive(r.status))}
              title={
                w.relief.some((r) => reliefLive(r.status))
                  ? "A VAT relief claim on it is in progress or refunded"
                  : undefined
              }
              onClick={() => setReversing(true)}
            >
              <Undo2 aria-hidden className="size-5" /> Reverse
            </button>
          )}
        </section>
      )}
      <ErrorNotice error={step.error} friendly={CREDIT_ERROR} />
      {reversing && <ReverseDialog w={w} onClose={() => setReversing(false)} />}
    </>
  );
}

function Decision({
  w,
  onReload,
  block,
}: {
  w: WriteOff;
  onReload: () => void;
  block: ReturnType<typeof useBlockCustomer>;
}) {
  const me = useCurrentMe();
  const access = creditControlAccess(me);
  const canBlock = customerAccess(me).block;
  const step = useStepWriteOff();
  const keys = { approve: useIdempotencyKey(), reject: useIdempotencyKey() };
  const [comment, setComment] = useState("");
  const [alsoBlock, setAlsoBlock] = useState(false);
  const [missing, setMissing] = useState(false);
  const decision = access.approve
    ? writeOffDecision(w, me.user_id)
    : { allowed: false, reason: "You created this. Another approver must decide." };
  const stale = step.error?.code === "VERSION_CONFLICT";

  const run = (s: "approve" | "reject") => {
    if (s === "reject" && !comment.trim()) return setMissing(true);
    setMissing(false);
    const k = keys[s];
    step.mutate(
      { id: w.id, step: s, expected_version: w.version, comment, key: k.key() },
      {
        onSuccess: (done) => {
          k.renew();
          if (s === "approve" && alsoBlock)
            block.mutate({
              customerId: w.customer_id,
              reason: `Written off ${done.code ?? ""}: ${comment.trim() || w.reason}`.slice(0, 500),
            });
        },
        onError: (e) => e.status >= 400 && e.status < 500 && k.renew(),
      },
    );
  };
  const busy = (s: string) => step.isPending && step.variables?.step === s;

  return (
    <section
      aria-labelledby="decision-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="decision-heading" className="text-xl font-bold">
        Decision
      </h2>
      <Field
        label="Comment"
        hint="Required to reject."
        error={missing ? "Say why you reject it." : undefined}
      >
        {(p) => (
          <textarea
            {...p}
            maxLength={1000}
            disabled={!decision.allowed}
            className={clsx(inputClass, "min-h-20 py-2")}
            value={comment}
            onChange={(e) => {
              setComment(e.target.value);
              setMissing(false);
            }}
          />
        )}
      </Field>
      {canBlock && decision.allowed && (
        <CheckboxField
          label="Also block the customer"
          checked={alsoBlock}
          onChange={setAlsoBlock}
        />
      )}
      <div className="flex flex-col gap-2 sm:flex-row">
        <button
          type="button"
          className="btn btn-primary"
          disabled={!decision.allowed || step.isPending}
          aria-describedby={!decision.allowed ? "write-off-why" : undefined}
          onClick={() => run("approve")}
        >
          {busy("approve") ? (
            <Spinner className="size-5" />
          ) : (
            <CheckCircle2 aria-hidden className="size-5" />
          )}
          Approve &amp; post write-off
        </button>
        <button
          type="button"
          className="btn btn-danger-outline"
          disabled={!decision.allowed || step.isPending}
          aria-describedby={!decision.allowed ? "write-off-why" : undefined}
          onClick={() => run("reject")}
        >
          {busy("reject") ? (
            <Spinner className="size-5" />
          ) : (
            <Undo2 aria-hidden className="size-5" />
          )}
          Reject
        </button>
      </div>
      {!decision.allowed && (
        <p
          id="write-off-why"
          className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning"
        >
          {decision.reason}
        </p>
      )}
      {stale ? (
        <div
          role="alert"
          className="flex flex-wrap items-center justify-between gap-2 rounded-control bg-warning-50 px-4 py-3 text-sm text-warning"
        >
          <span className="font-semibold">This write-off changed since you opened it.</span>
          <button type="button" className="btn btn-outline" onClick={onReload}>
            Reload
          </button>
        </div>
      ) : (
        <ErrorNotice error={step.error} friendly={CREDIT_ERROR} />
      )}
    </section>
  );
}

function BlockResult({ block }: { block: ReturnType<typeof useBlockCustomer> }) {
  if (block.isPending) return <Loading label="Blocking the customer…" />;
  if (block.isSuccess)
    return (
      <p role="status" className="rounded-control bg-success-50 px-3 py-2 text-sm text-success">
        Customer blocked.
      </p>
    );
  if (block.error)
    return (
      <div role="alert" className="rounded-control bg-danger-50 px-3 py-2 text-sm text-danger">
        <p className="font-semibold">
          The write-off is posted, but the customer could not be blocked: {block.error.message}
        </p>
        <p>Block them from the customer page.</p>
      </div>
    );
  return null;
}

/** Undoes a posted write-off: a reversing entry; the invoices are open again. */
function ReverseDialog({ w, onClose }: { w: WriteOff; onClose: () => void }) {
  const step = useStepWriteOff();
  const idem = useIdempotencyKey();
  const [reason, setReason] = useState("");
  const [missing, setMissing] = useState(false);
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Reverse ${w.code ?? "write-off"}`}
      description="Posts a reversing entry; the invoices are open again for the amounts written off."
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          if (!reason.trim()) return setMissing(true);
          step.mutate(
            {
              id: w.id,
              step: "reverse",
              expected_version: w.version,
              comment: reason,
              key: idem.key(),
            },
            {
              onSuccess: () => {
                idem.renew();
                onClose();
              },
              onError: (err) => err.status >= 400 && err.status < 500 && idem.renew(),
            },
          );
        }}
      >
        <Field label="Reason (required)" error={missing ? "Say why it is reversed." : undefined}>
          {(p) => (
            <textarea
              {...p}
              maxLength={500}
              className={clsx(inputClass, "min-h-24 py-2")}
              value={reason}
              onChange={(e) => {
                setReason(e.target.value);
                setMissing(false);
              }}
            />
          )}
        </Field>
        <ErrorNotice error={step.error} friendly={CREDIT_ERROR} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-danger-outline" disabled={step.isPending}>
            {step.isPending && <Spinner className="size-5" />} Reverse write-off
          </button>
        </div>
      </form>
    </Dialog>
  );
}

/** Design F3b: write-offs matched to an invoice, on the invoice's page (finance readers). */
export function InvoiceWriteOffs({
  customerId,
  document,
}: {
  customerId: string;
  document: string;
}) {
  const list = useWriteOffs({ customer_id: customerId });
  const items = (list.data?.items ?? []).filter((w) =>
    w.lines.some((l) => l.document === document),
  );
  if (list.isPending || list.error || items.length === 0) return null;
  return (
    <section
      aria-labelledby="write-offs-on-invoice"
      className="glass flex flex-col gap-2 px-5 py-5 sm:px-7"
    >
      <h2 id="write-offs-on-invoice" className="text-lg font-bold">
        Write-offs
      </h2>
      <ul className="flex flex-col divide-y divide-line text-sm">
        {items.map((w) => {
          const line = w.lines.find((l) => l.document === document)!;
          return (
            <li key={w.id} className="flex flex-wrap items-center justify-between gap-2 py-2">
              <Link
                to="/finance/write-offs/$writeOffId"
                params={{ writeOffId: w.id }}
                className="font-semibold"
              >
                {w.code ?? "Write-off request"}
              </Link>
              <span className="tabular-nums">KES {amount(line.amount)}</span>
              <span className="text-ink-subtle">
                {w.decided_by_name
                  ? `approved by ${w.decided_by_name}`
                  : `requested by ${w.requested_by_name}`}
              </span>
              <WriteOffPill status={w.status} />
            </li>
          );
        })}
      </ul>
    </section>
  );
}
