//! Email an approved purchase order to the supplier (plan purchase-order-documents C.2).
//! Medina proposes To, the subject and the message from a fixed template; staff may edit
//! them. The attachment is always the order's PDF. Sending does not mark the order sent:
//! "Record as sent" on the order still does that.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Paperclip, Send, X } from "lucide-react";
import { useId, useState, type FormEvent, type KeyboardEvent } from "react";
import { ApiError } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { fieldErrors } from "../../components/fieldErrors";
import { useIdempotencyKey } from "../../lib/idempotency";
import { Loading } from "../products/ProductsShell";
import { useProcurementAccess } from "./access";
import {
  addAddresses,
  addressList,
  addressProblems,
  isEmailAddress,
  splitAddresses,
} from "./addresses";
import {
  useDownloadOrderPdf,
  useEmailDraft,
  useOrder,
  useSendOrderEmail,
  type OrderEmailDraft,
} from "./api";
import { ProcurementShell } from "./ProcurementShell";

const MAX_SUBJECT = 200;
const MAX_BODY = 5000;

export function OrderEmailPage({ orderId }: { orderId: string }) {
  const access = useProcurementAccess();
  const draft = useEmailDraft(access.draft ? orderId : null);
  const title = draft.data
    ? `Email purchase order ${draft.data.number_label}`
    : "Email purchase order";
  return (
    <ProcurementShell
      tab="orders"
      crumbs={[
        { label: "Purchase orders", to: "/procurement" },
        { label: draft.data?.number_label ?? "Order", to: `/procurement/orders/${orderId}` },
        { label: "Email" },
      ]}
    >
      <div className="mx-auto flex max-w-3xl flex-col gap-6">
        <h1 className="text-2xl font-bold text-ink">{title}</h1>
        {!access.draft ? (
          <p className="glass p-6">Only procurement can email purchase orders to suppliers.</p>
        ) : (
          <>
            {draft.isPending && <Loading />}
            <ErrorNotice error={draft.error} />
            {draft.data && <EmailForm draft={draft.data} />}
          </>
        )}
        <Link
          to="/procurement/orders/$orderId"
          params={{ orderId }}
          className="text-sm font-semibold text-brand-700 hover:underline"
        >
          Back to the order
        </Link>
      </div>
    </ProcurementShell>
  );
}

function EmailForm({ draft }: { draft: OrderEmailDraft }) {
  const navigate = useNavigate();
  const order = useOrder(draft.order_id);
  const send = useSendOrderEmail(draft.order_id);
  const pdf = useDownloadOrderPdf();
  const idem = useIdempotencyKey();
  const [to, setTo] = useState(draft.to);
  const [cc, setCc] = useState(draft.cc);
  const [subject, setSubject] = useState(draft.subject);
  const [body, setBody] = useState(draft.body);
  const problems = addressProblems(to, cc);
  const server = send.error instanceof ApiError ? fieldErrors(send.error.fields) : {};
  const serverAddress = (field: "to" | "cc") =>
    Object.entries(server).find(([k]) => k === field || k.startsWith(`${field}[`))?.[1];
  const subjectError = !subject.trim()
    ? "Write a subject."
    : subject.trim().length > MAX_SUBJECT
      ? `At most ${MAX_SUBJECT} characters.`
      : server.subject;
  const bodyError = !body.trim()
    ? "Write a message."
    : body.trim().length > MAX_BODY
      ? `At most ${MAX_BODY} characters.`
      : server.body;
  const invalid =
    Boolean(problems.to || problems.cc || !subject.trim() || !body.trim()) ||
    subject.trim().length > MAX_SUBJECT ||
    body.trim().length > MAX_BODY;
  const enabled = draft.enabled;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (invalid || !enabled) return;
    send.mutate(
      { body: { to, cc, subject, body }, key: idem.key() },
      {
        onSuccess: (sent) => {
          idem.renew();
          void navigate({
            to: "/procurement/orders/$orderId",
            params: { orderId: draft.order_id },
            search: { emailed: addressList([...sent.to, ...sent.cc]) },
          });
        },
        onError: (err) => {
          // A refusal or a failure the server recorded: the next send is a new intent.
          if ((err.status >= 400 && err.status < 500) || err.status === 502) idem.renew();
        },
      },
    );
  };

  return (
    <form onSubmit={submit} className="glass flex flex-col gap-5 p-5 sm:p-7" aria-label="Email">
      {!enabled && (
        <p role="status" className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
          Email is not set up on this Medina, so it cannot send. Download the PDF and send it from
          your own email.
        </p>
      )}
      {draft.from && (
        <p className="text-sm text-ink-muted">
          <span className="font-semibold text-ink">From</span> {draft.from}
        </p>
      )}
      <AddressInput
        label="To"
        addresses={to}
        onChange={setTo}
        suggestions={draft.suggestions}
        error={problems.to ?? serverAddress("to")}
      />
      <AddressInput
        label="Cc"
        addresses={cc}
        onChange={setCc}
        suggestions={draft.suggestions}
        error={problems.cc ?? serverAddress("cc")}
      />
      <Field label="Subject" error={subjectError}>
        {(p) => (
          <input
            {...p}
            className={inputClass}
            value={subject}
            maxLength={MAX_SUBJECT + 50}
            onChange={(e) => setSubject(e.target.value)}
          />
        )}
      </Field>
      <Field label="Message" error={bodyError}>
        {(p) => (
          <textarea
            {...p}
            className={clsx(inputClass, "min-h-64 py-2 leading-relaxed")}
            value={body}
            onChange={(e) => setBody(e.target.value)}
          />
        )}
      </Field>
      <div className="flex flex-col gap-1.5">
        <span className="text-sm font-semibold text-ink">Attachment</span>
        <div>
          <button
            type="button"
            className="chip inline-flex min-h-10 items-center gap-2 bg-canvas px-3 py-1.5 text-sm font-semibold text-ink hover:bg-brand-50"
            title="Open the PDF"
            disabled={pdf.isPending || !order.data}
            onClick={() =>
              order.data && pdf.mutate({ id: draft.order_id, number: order.data.number })
            }
          >
            {pdf.isPending ? (
              <Spinner className="size-4" />
            ) : (
              <Paperclip aria-hidden className="size-4" />
            )}
            {draft.attachment.filename}
            {draft.attachment.size_bytes > 0 && (
              <span className="font-normal text-ink-subtle">
                {Math.max(1, Math.round(draft.attachment.size_bytes / 1024))} KB
              </span>
            )}
          </button>
        </div>
        <p className="text-xs text-ink-subtle">Always the order's PDF; it cannot be changed.</p>
        <ErrorNotice error={pdf.error} />
      </div>
      <ErrorNotice error={send.error} />
      <div className="flex flex-wrap gap-2">
        <button
          type="submit"
          className="btn btn-primary gap-2"
          disabled={!enabled || invalid || send.isPending}
        >
          {send.isPending ? (
            <Spinner className="size-4" />
          ) : (
            <Send aria-hidden className="size-4" />
          )}{" "}
          Send
        </button>
        <Link
          to="/procurement/orders/$orderId"
          params={{ orderId: draft.order_id }}
          className="btn btn-outline"
        >
          Cancel
        </Link>
      </div>
      <p className="text-sm text-ink-muted">
        Sending does not mark the order as sent: use Record as sent on the order afterwards.
      </p>
    </form>
  );
}

/** Addresses as chips: type and press Enter or a comma to add, × to remove. */
function AddressInput({
  label,
  addresses,
  onChange,
  suggestions,
  error,
}: {
  label: string;
  addresses: string[];
  onChange: (next: string[]) => void;
  suggestions: OrderEmailDraft["suggestions"];
  error?: string;
}) {
  const id = useId();
  const listId = `${id}-suggestions`;
  const [text, setText] = useState("");
  const commit = (raw: string) => {
    const added = splitAddresses(raw);
    if (added.length) onChange(addAddresses(addresses, added));
    setText("");
  };
  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter" || e.key === "," || e.key === ";") {
      e.preventDefault();
      commit(text);
    } else if (e.key === "Backspace" && !text && addresses.length) {
      onChange(addresses.slice(0, -1));
    }
  };
  const remaining = suggestions.filter(
    (s) => !addresses.some((a) => a.toLowerCase() === s.email.toLowerCase()),
  );
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-sm font-semibold text-ink">
        {label}
      </label>
      <div
        className={clsx(
          "flex min-h-11 flex-wrap items-center gap-1.5 rounded-control border bg-white px-2 py-1.5 focus-within:border-brand-500 focus-within:ring-2 focus-within:ring-brand-200",
          error ? "border-danger" : "border-line",
        )}
      >
        <ul aria-label={`${label} addresses`} className="contents">
          {addresses.map((a) => {
            const ok = isEmailAddress(a);
            return (
              <li
                key={a}
                className={clsx(
                  "chip inline-flex items-center gap-1 px-2 py-0.5 text-sm",
                  ok ? "bg-brand-50 text-brand-700" : "bg-danger-50 text-danger",
                )}
                title={ok ? undefined : "Not an email address"}
                aria-invalid={ok ? undefined : true}
              >
                {a}
                <button
                  type="button"
                  aria-label={`Remove ${a}`}
                  className="rounded-full p-0.5 hover:bg-white/70"
                  onClick={() => onChange(addresses.filter((x) => x !== a))}
                >
                  <X aria-hidden className="size-3.5" />
                </button>
              </li>
            );
          })}
        </ul>
        <input
          id={id}
          list={listId}
          type="text"
          inputMode="email"
          autoComplete="off"
          className="min-w-40 flex-1 border-0 bg-transparent px-1 py-1 text-ink outline-none"
          placeholder={addresses.length ? "" : "Type an address and press Enter"}
          value={text}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? `${id}-err` : undefined}
          onChange={(e) => {
            const v = e.target.value;
            // Picking a suggestion fills the whole address at once.
            if (remaining.some((s) => s.email === v)) commit(v);
            else setText(v);
          }}
          onKeyDown={onKey}
          onBlur={() => text.trim() && commit(text)}
        />
        <datalist id={listId}>
          {remaining.map((s) => (
            <option key={s.email} value={s.email}>
              {[s.name, s.role].filter(Boolean).join(" · ")}
            </option>
          ))}
        </datalist>
      </div>
      {remaining.length > 0 && (
        <div className="flex flex-wrap gap-1.5" aria-label={`Suggested for ${label}`}>
          {remaining.map((s) => (
            <button
              key={s.email}
              type="button"
              className="rounded-full border border-line px-2.5 py-0.5 text-xs text-ink-muted hover:border-brand-500 hover:text-brand-700"
              onClick={() => onChange(addAddresses(addresses, [s.email]))}
            >
              + {s.name}
              {s.role ? ` (${s.role})` : ""} · {s.email}
            </button>
          ))}
        </div>
      )}
      {error && (
        <p id={`${id}-err`} role="alert" className="text-sm text-danger">
          {error}
        </p>
      )}
    </div>
  );
}
