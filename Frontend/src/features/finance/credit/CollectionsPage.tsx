//! Finance → Credit control → Collections (designs F11, F11p; plan `finance` phase 8.8): every
//! customer with something overdue, worst first (overdue amount × age), with who follows it
//! up, the current promise to pay and the row's actions: log a call (Telesales, purpose
//! collections), schedule a callback, record a promise (at most 30 days ahead), add a note. A
//! customer's drawer holds the promise history and the notes. Filters live in the URL. On a
//! phone the rows read as cards (F11p).

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { FileText, HandCoins, NotebookPen, Phone, PhoneForwarded } from "lucide-react";
import { useState } from "react";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { CheckboxField, Field, SelectField, TextField, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import type { Schemas } from "../../../api/client";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { ScheduleCallbackDialog } from "../../telesales/CallbackDialogs";
import { DIRECTION_LABEL, OUTCOME_LABEL, OUTCOMES } from "../../telesales/telesales";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { CreditNav } from "./CreditNav";
import {
  useAddNote,
  useAssignCollections,
  useCollectionNotes,
  useLogCollectionCall,
  usePromises,
  useRecordPromise,
  useCollectors,
  useWorklist,
} from "./creditApi";
import {
  BANDS,
  CREDIT_ERROR,
  PROMISE_DAYS,
  PROMISE_STATUS_LABEL,
  PROMISE_STATUS_TONE,
  STATUS_WORD,
  addDays,
  checkPromise,
  cleanMoney,
  creditControlAccess,
  isAutoHold,
  isBand,
  type PaymentPromise,
  type PromiseErrors,
  type PromiseForm,
  type WorklistRow,
} from "./creditControl";

export interface CollectionsSearch {
  /** "me", or a collector's id. */
  assignee?: string;
  branch?: string;
  broken?: boolean;
  band?: string;
  /** The customer whose drawer is open. */
  customer?: string;
}

type Action = { kind: "call" | "callback" | "promise" | "note"; row: WorklistRow };

const num = "px-3 py-2 text-right tabular-nums whitespace-nowrap";

export function CollectionsPage(search: CollectionsSearch) {
  const me = useCurrentMe();
  const access = creditControlAccess(me);
  const navigate = useNavigate();
  const band = isBand(search.band) ? search.band : undefined;
  const assignee = search.assignee === "me" ? me.user_id : search.assignee;
  const list = useWorklist(
    { assignee_id: assignee, branch_id: search.branch, broken_only: search.broken, band },
    access.worklist,
  );
  const [action, setAction] = useState<Action | null>(null);
  const go = (next: Partial<CollectionsSearch>) =>
    void navigate({ to: "/finance/collections", search: { ...search, ...next }, replace: true });
  const rows = list.data?.items ?? [];
  // Everyone holding finance.collections, me first; anyone assigned on the list but no longer
  // collecting stays visible on their row.
  const people = useCollectors(access.worklist);
  const collectors = [
    ...new Map([
      [me.user_id, `${me.display_name} (me)`] as const,
      ...(people.data?.items ?? [])
        .filter((c) => c.user_id !== me.user_id)
        .map((c) => [c.user_id, c.name] as const),
      ...rows
        .filter((r) => r.assignee_id && r.assignee_id !== me.user_id)
        .map((r) => [r.assignee_id!, r.assignee_name ?? "Someone"] as const),
    ]),
  ];
  const drawer = rows.find((r) => r.customer_id === search.customer);

  return (
    <FinanceShell tab="credit" collect crumbs={[{ label: "Collections" }]}>
      {!access.worklist ? (
        <NoAccess what="collections" />
      ) : (
        <div className="mx-auto flex max-w-7xl flex-col gap-5">
          <CreditNav active="collections" />
          <header>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Collections worklist
            </h1>
            <p className="mt-1 max-w-3xl text-ink-subtle">
              Ordered by overdue amount × age · ages from posted invoices&apos; balance due ·
              assigned to a person
              {list.data ? ` · ${list.data.total} customer${list.data.total === 1 ? "" : "s"}` : ""}
            </p>
          </header>

          <section
            aria-labelledby="worklist-heading"
            className="glass flex flex-col gap-3 px-4 py-4 sm:px-7 sm:py-5"
          >
            <h2 id="worklist-heading" className="sr-only">
              Customers to collect from
            </h2>
            <div className="flex flex-wrap items-end gap-4">
              <SelectField
                label="Assigned"
                className="w-full sm:w-56"
                value={search.assignee ?? ""}
                placeholder="Everyone"
                options={collectors.map(([id, name]) => ({
                  value: id === me.user_id ? "me" : id,
                  label: name,
                }))}
                onChange={(v) => go({ assignee: v || undefined })}
              />
              <SelectField
                label="Branch"
                className="w-full sm:w-48"
                value={search.branch ?? ""}
                placeholder="All branches"
                options={me.branches.map((b) => ({ value: b.branch.id, label: b.branch.name }))}
                onChange={(v) => go({ branch: v || undefined })}
              />
              <SelectField
                label="Oldest overdue"
                className="w-full sm:w-44"
                value={band ?? ""}
                placeholder="Any age"
                options={BANDS.map(([value, label]) => ({ value, label }))}
                onChange={(v) => go({ band: v || undefined })}
              />
              <CheckboxField
                label="Broken promises"
                checked={!!search.broken}
                onChange={(b) => go({ broken: b || undefined })}
              />
            </div>
            {list.isPending ? (
              <Loading />
            ) : list.error ? (
              <ErrorNotice error={list.error} friendly={CREDIT_ERROR} />
            ) : rows.length === 0 ? (
              <p>
                {search.assignee || search.branch || search.broken || band
                  ? "No customer matches these filters."
                  : "Nobody owes anything overdue."}
              </p>
            ) : (
              <>
                <WorklistTable
                  rows={rows}
                  collectors={collectors}
                  onAction={setAction}
                  onOpen={(id) => go({ customer: id })}
                />
                <WorklistCards
                  rows={rows}
                  onAction={setAction}
                  onOpen={(id) => go({ customer: id })}
                />
              </>
            )}
          </section>
        </div>
      )}
      {action?.kind === "call" && (
        <LogCallDialog row={action.row} onClose={() => setAction(null)} />
      )}
      {action?.kind === "callback" && action.row.home_branch_id && (
        <ScheduleCallbackDialog
          open
          onOpenChange={(o) => !o && setAction(null)}
          customer={{ id: action.row.customer_id, name: action.row.customer_name }}
          siteId={action.row.home_branch_id}
          purpose="collections"
        />
      )}
      {action?.kind === "promise" && (
        <PromiseDialog row={action.row} onClose={() => setAction(null)} />
      )}
      {action?.kind === "note" && <NoteDialog row={action.row} onClose={() => setAction(null)} />}
      {drawer && (
        <CustomerDrawer
          row={drawer}
          onClose={() => go({ customer: undefined })}
          onAction={(kind) => {
            setAction({ kind, row: drawer });
            go({ customer: undefined });
          }}
        />
      )}
    </FinanceShell>
  );
}

function CustomerStatus({ row: r }: { row: WorklistRow }) {
  return (
    <span className="flex flex-wrap gap-1">
      {r.write_off_requested && <Pill tone="bg-danger-50 text-danger">Write-off requested</Pill>}
      {r.status !== "active" && (
        <Pill
          tone={r.status === "blocked" ? "bg-danger-50 text-danger" : "bg-warning-50 text-warning"}
        >
          {isAutoHold(r) ? "Auto-hold" : (STATUS_WORD[r.status] ?? r.status)}
        </Pill>
      )}
    </span>
  );
}

function PromiseCell({ promise: p }: { promise: PaymentPromise | null | undefined }) {
  if (!p) return <span className="text-ink-subtle">—</span>;
  return (
    <span className="flex flex-col items-start gap-1">
      <Pill tone={PROMISE_STATUS_TONE[p.status]}>{PROMISE_STATUS_LABEL[p.status]}</Pill>
      <span className="text-xs text-ink-subtle">
        {amount(p.amount)} by {formatDate(p.due_on)}
        {p.status !== "open" ? ` · paid ${amount(p.paid)}` : ""}
      </span>
    </span>
  );
}

function RowActions({
  row: r,
  onAction,
  compact = false,
}: {
  row: WorklistRow;
  onAction: (a: Action) => void;
  compact?: boolean;
}) {
  const access = creditControlAccess(useCurrentMe());
  const btn = clsx("btn btn-outline", compact ? "min-h-11 px-3" : "min-h-9 px-2.5 text-sm");
  return (
    <div className="flex flex-wrap gap-1.5">
      {access.collect && (
        <>
          <button
            type="button"
            className={btn}
            aria-label={`Log call with ${r.customer_name}`}
            disabled={!r.home_branch_id}
            onClick={() => onAction({ kind: "call", row: r })}
          >
            <Phone aria-hidden className="size-4" />
            {!compact && "Call"}
          </button>
          <button
            type="button"
            className={btn}
            aria-label={`Record promise for ${r.customer_name}`}
            onClick={() => onAction({ kind: "promise", row: r })}
          >
            <HandCoins aria-hidden className="size-4" /> Promise
          </button>
          {!compact && (
            <>
              <button
                type="button"
                className={btn}
                aria-label={`Schedule callback for ${r.customer_name}`}
                disabled={!r.home_branch_id}
                onClick={() => onAction({ kind: "callback", row: r })}
              >
                <PhoneForwarded aria-hidden className="size-4" /> Callback
              </button>
              <button
                type="button"
                className={btn}
                aria-label={`Add note for ${r.customer_name}`}
                onClick={() => onAction({ kind: "note", row: r })}
              >
                <NotebookPen aria-hidden className="size-4" /> Note
              </button>
            </>
          )}
        </>
      )}
      {access.read && (
        <Link
          to="/finance/statements"
          search={{ customer: r.customer_id }}
          className={btn}
          aria-label={`Statement of ${r.customer_name}`}
        >
          <FileText aria-hidden className="size-4" /> Statement
        </Link>
      )}
    </div>
  );
}

function WorklistTable({
  rows,
  collectors,
  onAction,
  onOpen,
}: {
  rows: WorklistRow[];
  collectors: Array<readonly [string, string]>;
  onAction: (a: Action) => void;
  onOpen: (customerId: string) => void;
}) {
  const access = creditControlAccess(useCurrentMe());
  const assign = useAssignCollections();
  return (
    <div className="relative hidden overflow-x-auto rounded-control border border-line md:block">
      <table className="w-full min-w-[60rem] border-collapse text-sm">
        <caption className="sr-only">Collections worklist</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            <th scope="col" className="px-3 py-2">
              #
            </th>
            <th scope="col" className="px-3 py-2">
              Customer
            </th>
            <th scope="col" className={num}>
              Overdue
            </th>
            <th scope="col" className={num}>
              Oldest (days)
            </th>
            <th scope="col" className="px-3 py-2">
              Assigned
            </th>
            <th scope="col" className="px-3 py-2">
              Status
            </th>
            <th scope="col" className="px-3 py-2">
              Promise
            </th>
            <th scope="col" className="px-3 py-2">
              Actions
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {rows.map((r, i) => (
            <tr key={r.customer_id} className="align-top">
              <td className="px-3 py-2 text-ink-subtle">{i + 1}</td>
              <th scope="row" className="px-3 py-2 text-left font-normal">
                <button
                  type="button"
                  className="text-left font-semibold text-brand-700 hover:underline"
                  onClick={() => onOpen(r.customer_id)}
                >
                  {r.customer_name}
                </button>
                <span className="block text-xs text-ink-subtle">
                  {r.customer_code}
                  {r.home_branch_name ? ` · ${r.home_branch_name}` : ""}
                  {r.last_call_at ? ` · last call ${formatDateTime(r.last_call_at)}` : ""}
                </span>
              </th>
              <td className={clsx(num, "font-bold")}>{amount(r.overdue)}</td>
              <td className={num}>{r.oldest_days ?? "—"}</td>
              <td className="px-3 py-2">
                {access.collect ? (
                  <select
                    aria-label={`Assigned for ${r.customer_name}`}
                    className={clsx(inputClass, "min-h-9 w-44 py-1 text-sm")}
                    value={r.assignee_id ?? ""}
                    disabled={assign.isPending}
                    onChange={(e) =>
                      assign.mutate({
                        customerId: r.customer_id,
                        assigneeId: e.target.value || null,
                      })
                    }
                  >
                    <option value="">Nobody</option>
                    {[
                      ...collectors,
                      ...(r.assignee_id && !collectors.some(([id]) => id === r.assignee_id)
                        ? [[r.assignee_id, r.assignee_name ?? "Someone"] as const]
                        : []),
                    ].map(([id, name]) => (
                      <option key={id} value={id}>
                        {name}
                      </option>
                    ))}
                  </select>
                ) : (
                  (r.assignee_name ?? "—")
                )}
              </td>
              <td className="px-3 py-2">
                <CustomerStatus row={r} />
              </td>
              <td className="px-3 py-2">
                <PromiseCell promise={r.promise} />
              </td>
              <td className="px-3 py-2">
                <RowActions row={r} onAction={onAction} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <ErrorNotice error={assign.error} friendly={CREDIT_ERROR} />
    </div>
  );
}

/** Design F11p: one card per customer, call and promise at hand. */
function WorklistCards({
  rows,
  onAction,
  onOpen,
}: {
  rows: WorklistRow[];
  onAction: (a: Action) => void;
  onOpen: (customerId: string) => void;
}) {
  return (
    <ul aria-label="Collections worklist" className="flex flex-col gap-3 md:hidden">
      {rows.map((r) => (
        <li key={r.customer_id} className="rounded-card border border-line bg-white p-4">
          <div className="flex flex-wrap items-start justify-between gap-2">
            <button
              type="button"
              className="text-left font-bold text-brand-700"
              onClick={() => onOpen(r.customer_id)}
            >
              {r.customer_name}
            </button>
            <CustomerStatus row={r} />
          </div>
          <p className="mt-1 text-sm">
            Overdue <span className="font-bold tabular-nums">{amount(r.overdue)}</span>
            {r.oldest_days != null ? ` · oldest ${r.oldest_days} days` : ""}
          </p>
          <p className="text-xs text-ink-subtle">
            {r.assignee_name ? `Assigned to ${r.assignee_name}` : "Not assigned"}
          </p>
          <div className="mt-2">
            <PromiseCell promise={r.promise} />
          </div>
          <div className="mt-3">
            <RowActions row={r} onAction={onAction} compact />
          </div>
        </li>
      ))}
    </ul>
  );
}

// ------------------------------------------------------------------- dialogs

const CALL_OUTCOMES = OUTCOMES.filter((o) => o !== "order_taken");

/** Logs a collection call that took place: Telesales keeps it, with purpose collections. */
function LogCallDialog({ row: r, onClose }: { row: WorklistRow; onClose: () => void }) {
  const log = useLogCollectionCall();
  const startKey = useIdempotencyKey();
  const endKey = useIdempotencyKey();
  const [started, setStarted] = useState<Schemas["CallDto"] | null>(null);
  const [direction, setDirection] = useState<"outbound" | "inbound">("outbound");
  const [outcome, setOutcome] = useState("");
  const [notes, setNotes] = useState("");
  const [missing, setMissing] = useState(false);
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Log call · ${r.customer_name}`}
      description="A collection call, kept with the customer's calls."
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          if (!outcome) return setMissing(true);
          log.mutate(
            {
              started,
              onStarted: setStarted,
              start: {
                customer_id: r.customer_id,
                site_id: r.home_branch_id!,
                direction,
                purpose: "collections",
              },
              end: { outcome: outcome as Schemas["CallOutcomeDto"], notes: notes.trim() || null },
              startKey: startKey.key(),
              endKey: endKey.key(),
            },
            {
              onSuccess: () => {
                startKey.renew();
                endKey.renew();
                onClose();
              },
            },
          );
        }}
      >
        <div className="grid gap-3 sm:grid-cols-2">
          <SelectField
            label="Direction"
            value={direction}
            options={(["outbound", "inbound"] as const).map((d) => ({
              value: d,
              label: DIRECTION_LABEL[d],
            }))}
            onChange={(d) => setDirection(d as "outbound" | "inbound")}
          />
          <SelectField
            label="Outcome"
            value={outcome}
            placeholder="Choose…"
            options={CALL_OUTCOMES.map((o) => ({ value: o, label: OUTCOME_LABEL[o] }))}
            onChange={(o) => {
              setOutcome(o);
              setMissing(false);
            }}
            error={missing ? "Choose what came of the call." : undefined}
          />
        </div>
        <Field label="Notes">
          {(p) => (
            <textarea
              {...p}
              maxLength={2000}
              className={clsx(inputClass, "min-h-24 py-2")}
              value={notes}
              onChange={(e) => setNotes(e.target.value)}
            />
          )}
        </Field>
        <ErrorNotice error={log.error} friendly={CREDIT_ERROR} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={log.isPending}>
            {log.isPending && <Spinner className="size-5" />} Log call
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function PromiseDialog({ row: r, onClose }: { row: WorklistRow; onClose: () => void }) {
  const today = localToday();
  const record = useRecordPromise(r.customer_id);
  const idem = useIdempotencyKey();
  const [form, setForm] = useState<PromiseForm>({
    amount: r.overdue,
    due_on: addDays(today, 7),
    note: "",
  });
  const [errors, setErrors] = useState<PromiseErrors>({});
  const open = r.promise?.status === "open" ? r.promise : null;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Record promise to pay · ${r.customer_name}`}
      description={`Overdue ${amount(r.overdue)}`}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          const found = checkPromise(form, today);
          setErrors(found);
          if (Object.keys(found).length) return;
          record.mutate(
            {
              key: idem.key(),
              body: {
                amount: cleanMoney(form.amount),
                due_on: form.due_on,
                note: form.note.trim() || null,
              },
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
        <div className="grid gap-3 sm:grid-cols-2">
          <TextField
            label="Amount (KES)"
            inputMode="decimal"
            value={form.amount}
            error={errors.amount}
            onChange={(v) => setForm((f) => ({ ...f, amount: v }))}
          />
          <Field label="By date" error={errors.due_on} hint={`At most ${PROMISE_DAYS} days ahead.`}>
            {(p) => (
              <input
                {...p}
                type="date"
                min={today}
                max={addDays(today, PROMISE_DAYS)}
                className={inputClass}
                value={form.due_on}
                onChange={(e) => setForm((f) => ({ ...f, due_on: e.target.value }))}
              />
            )}
          </Field>
        </div>
        <Field label="Note">
          {(p) => (
            <textarea
              {...p}
              maxLength={1000}
              className={clsx(inputClass, "min-h-20 py-2")}
              value={form.note}
              onChange={(e) => setForm((f) => ({ ...f, note: e.target.value }))}
            />
          )}
        </Field>
        <p className="text-sm text-ink-subtle">
          {open
            ? `Replaces the open promise of ${amount(open.amount)} by ${formatDate(open.due_on)}. `
            : ""}
          If it isn&apos;t paid by the date, the row shows &ldquo;Promise broken&rdquo;.
        </p>
        <ErrorNotice error={record.error} friendly={CREDIT_ERROR} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={record.isPending}>
            {record.isPending && <Spinner className="size-5" />} Save promise
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function NoteForm({ customerId, onDone }: { customerId: string; onDone?: () => void }) {
  const add = useAddNote(customerId);
  const idem = useIdempotencyKey();
  const [body, setBody] = useState("");
  const [suggest, setSuggest] = useState(false);
  const [missing, setMissing] = useState(false);
  return (
    <form
      className="flex flex-col gap-3"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        if (!body.trim()) return setMissing(true);
        add.mutate(
          { key: idem.key(), body: { body: body.trim(), suggests_write_off: suggest } },
          {
            onSuccess: () => {
              idem.renew();
              setBody("");
              setSuggest(false);
              onDone?.();
            },
            onError: (err) => err.status >= 400 && err.status < 500 && idem.renew(),
          },
        );
      }}
    >
      <Field label="Note" error={missing ? "Write the note." : undefined}>
        {(p) => (
          <textarea
            {...p}
            maxLength={2000}
            className={clsx(inputClass, "min-h-20 py-2")}
            value={body}
            onChange={(e) => {
              setBody(e.target.value);
              setMissing(false);
            }}
          />
        )}
      </Field>
      <CheckboxField
        label="Suggest a write-off to finance"
        checked={suggest}
        onChange={setSuggest}
      />
      <ErrorNotice error={add.error} friendly={CREDIT_ERROR} />
      <div className="flex justify-end">
        <button type="submit" className="btn btn-primary" disabled={add.isPending}>
          {add.isPending && <Spinner className="size-5" />} Add note
        </button>
      </div>
    </form>
  );
}

function NoteDialog({ row: r, onClose }: { row: WorklistRow; onClose: () => void }) {
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={`Add note · ${r.customer_name}`}>
      <NoteForm customerId={r.customer_id} onDone={onClose} />
    </Dialog>
  );
}

/** A customer's collections: overdue, promises (newest first) and notes. */
function CustomerDrawer({
  row: r,
  onClose,
  onAction,
}: {
  row: WorklistRow;
  onClose: () => void;
  onAction: (kind: Action["kind"]) => void;
}) {
  const access = creditControlAccess(useCurrentMe());
  const promises = usePromises(r.customer_id);
  const notes = useCollectionNotes(r.customer_id);
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={r.customer_name}
      description={`${r.customer_code} · overdue ${amount(r.overdue)}${r.oldest_days != null ? ` · oldest ${r.oldest_days} days` : ""}`}
    >
      <div className="flex flex-col gap-5">
        <div className="flex flex-wrap gap-2">
          <CustomerStatus row={r} />
          {access.read && (
            <Link
              to="/finance/credit/$customerId"
              params={{ customerId: r.customer_id }}
              className="text-sm font-semibold"
            >
              Credit profile
            </Link>
          )}
        </div>
        {access.collect && (
          <div className="flex flex-wrap gap-2">
            <button type="button" className="btn btn-outline" onClick={() => onAction("call")}>
              <Phone aria-hidden className="size-4" /> Log call
            </button>
            <button type="button" className="btn btn-outline" onClick={() => onAction("promise")}>
              <HandCoins aria-hidden className="size-4" /> Promise
            </button>
          </div>
        )}
        <section aria-labelledby="promises-heading">
          <h3 id="promises-heading" className="font-bold">
            Promises to pay
          </h3>
          {promises.isPending ? (
            <Loading />
          ) : promises.error ? (
            <ErrorNotice error={promises.error} friendly={CREDIT_ERROR} />
          ) : promises.data.length === 0 ? (
            <p className="text-sm text-ink-subtle">No promises yet.</p>
          ) : (
            <ul aria-label="Promise history" className="mt-2 flex flex-col divide-y divide-line">
              {promises.data.map((p) => (
                <li key={p.id} className="flex flex-col gap-1 py-2 text-sm">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-semibold tabular-nums">
                      {amount(p.amount)} by {formatDate(p.due_on)}
                    </span>
                    <Pill tone={PROMISE_STATUS_TONE[p.status]}>
                      {PROMISE_STATUS_LABEL[p.status]}
                    </Pill>
                    <span className="text-ink-subtle">paid {amount(p.paid)}</span>
                  </div>
                  <span className="text-xs text-ink-subtle">
                    {p.created_by_name}, {formatDateTime(p.created_at)}
                    {p.note ? ` · “${p.note}”` : ""}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </section>
        <section aria-labelledby="notes-heading" className="flex flex-col gap-2">
          <h3 id="notes-heading" className="font-bold">
            Notes
          </h3>
          {notes.isPending ? (
            <Loading />
          ) : notes.error ? (
            <ErrorNotice error={notes.error} friendly={CREDIT_ERROR} />
          ) : notes.data.length === 0 ? (
            <p className="text-sm text-ink-subtle">No notes yet.</p>
          ) : (
            <ul aria-label="Collection notes" className="flex flex-col divide-y divide-line">
              {notes.data.map((n) => (
                <li key={n.id} className="flex flex-col gap-1 py-2 text-sm">
                  <p>{n.body}</p>
                  <span className="text-xs text-ink-subtle">
                    {n.created_by_name}, {formatDateTime(n.created_at)}
                    {n.suggests_write_off ? " · suggests a write-off" : ""}
                  </span>
                </li>
              ))}
            </ul>
          )}
          {access.collect && <NoteForm customerId={r.customer_id} />}
        </section>
      </div>
    </Dialog>
  );
}
