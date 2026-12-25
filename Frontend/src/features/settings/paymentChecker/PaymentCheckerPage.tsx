//! Settings → Payment checker (plan `finance-revision` 5A, F2): one company phone per branch
//! that reads the "payment received" messages Medina's own till and Gulf account get. Finance
//! proposes a phone, the director approves it and sees a one-time code to type on the phone;
//! either side cancels it at once. A phone silent for ten minutes in opening hours is flagged.
//! Finance keeps the approved senders and the message patterns (each saved only with a real
//! message it reads) and deals with messages no pattern read. Heads of branch see their
//! phones and let a seller stopped after five wrong codes try again.

import clsx from "clsx";
import { useState } from "react";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, TextField, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { NoAccess } from "../../products/ProductsShell";
import { SettingsShell } from "../SettingsShell";
import {
  ACCOUNT_KIND_LABEL,
  DEVICE_STATUS_LABEL,
  checkerAccess,
  useApproveDevice,
  useCancelDevice,
  useClearStop,
  useCreatePattern,
  useDevices,
  usePatterns,
  useProposeDevice,
  useResolveUnread,
  useSenders,
  useStoppedSellers,
  useUnread,
  useWriteSender,
  type CheckerDevice,
  type DeviceApproval,
} from "../../finance/paymentChecker/api";

const newKey = () => crypto.randomUUID();

function fieldErrors(error: unknown): Record<string, string> {
  const fields = (error as { fields?: { field: string; message: string }[] } | null)?.fields ?? [];
  return Object.fromEntries(fields.map((f) => [f.field, f.message]));
}

function ProposeDialog({ onClose }: { onClose: () => void }) {
  const me = useCurrentMe();
  const propose = useProposeDevice();
  const [idem] = useState(newKey);
  const branches = me.branches.filter((b) => b.branch.active).map((b) => b.branch);
  const [branchId, setBranchId] = useState(branches[0]?.id ?? "");
  const [label, setLabel] = useState("");
  const [opensAt, setOpensAt] = useState("07:00");
  const [closesAt, setClosesAt] = useState("20:00");
  const errors = fieldErrors(propose.error);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="Propose a payment checker phone">
      <div className="flex flex-col gap-3">
        <p className="text-sm text-ink-subtle">
          A company phone kept at the branch, with a screen lock, holding the line the till's or
          Gulf's notices go to. The director approves it before it can pair.
        </p>
        <SelectField
          label="Branch"
          value={branchId}
          onChange={setBranchId}
          options={branches.map((b) => ({ value: b.id, label: b.name }))}
          error={errors.branch_id}
        />
        <TextField
          label="Which phone"
          hint="Such as “Till phone, front counter”"
          value={label}
          onChange={setLabel}
          error={errors.label}
          required
        />
        <div className="grid grid-cols-2 gap-3">
          <TextField
            label="Opens at"
            hint="HH:MM"
            value={opensAt}
            onChange={setOpensAt}
            error={errors.opens_at}
          />
          <TextField
            label="Closes at"
            hint="HH:MM"
            value={closesAt}
            onChange={setClosesAt}
            error={errors.closes_at}
          />
        </div>
        {propose.error && !Object.keys(errors).length && <ErrorNotice error={propose.error} />}
        <button
          type="button"
          className="btn btn-primary"
          disabled={propose.isPending}
          onClick={() =>
            propose.mutate(
              {
                body: { branch_id: branchId, label, opens_at: opensAt, closes_at: closesAt },
                idem,
              },
              { onSuccess: onClose },
            )
          }
        >
          Propose
        </button>
      </div>
    </Dialog>
  );
}

function CodeDialog({ approval, onClose }: { approval: DeviceApproval; onClose: () => void }) {
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="Pairing code">
      <div className="flex flex-col gap-3">
        <p className="text-sm">
          Type this code on <span className="font-semibold">{approval.device.label}</span> at{" "}
          {approval.device.branch_name}. It works once, until{" "}
          {approval.device.pairing_expires_at
            ? formatDateTime(approval.device.pairing_expires_at)
            : "tomorrow"}
          . It is not shown again.
        </p>
        <p
          className="bg-surface-muted rounded-card p-4 text-center font-mono text-3xl font-bold tracking-widest"
          data-testid="pairing-code"
        >
          {approval.pairing_code}
        </p>
        <button type="button" className="btn btn-primary" onClick={onClose}>
          Done
        </button>
      </div>
    </Dialog>
  );
}

function CancelDialog({ device, onClose }: { device: CheckerDevice; onClose: () => void }) {
  const cancel = useCancelDevice();
  const [idem] = useState(newKey);
  const [reason, setReason] = useState("");
  const errors = fieldErrors(cancel.error);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={`Cancel ${device.label}`}>
      <div className="flex flex-col gap-3">
        <p className="text-sm text-ink-subtle">
          The phone stops sending at once. A new phone needs a new proposal and approval.
        </p>
        <TextField label="Why" value={reason} onChange={setReason} error={errors.reason} required />
        {cancel.error && !Object.keys(errors).length && <ErrorNotice error={cancel.error} />}
        <button
          type="button"
          className="btn btn-danger"
          disabled={cancel.isPending}
          onClick={() => cancel.mutate({ device, reason, idem }, { onSuccess: onClose })}
        >
          Cancel the phone
        </button>
      </div>
    </Dialog>
  );
}

function Phones() {
  const me = useCurrentMe();
  const access = checkerAccess(me);
  const devices = useDevices();
  const approve = useApproveDevice();
  const [proposing, setProposing] = useState(false);
  const [approval, setApproval] = useState<DeviceApproval | null>(null);
  const [cancelling, setCancelling] = useState<CheckerDevice | null>(null);
  const silent = devices.data?.filter((d) => d.silent) ?? [];
  return (
    <section aria-labelledby="phones" className="flex flex-col gap-3">
      <div className="flex items-center justify-between gap-3">
        <h2 id="phones" className="text-lg font-bold">
          Phones
        </h2>
        {access.manage && (
          <button type="button" className="btn btn-secondary" onClick={() => setProposing(true)}>
            Propose a phone
          </button>
        )}
      </div>
      {silent.length > 0 && (
        <p
          role="alert"
          className="rounded-card bg-danger-50 px-4 py-3 text-sm font-semibold text-danger"
        >
          {silent.map((d) => d.branch_name).join(", ")}:{" "}
          {silent.length === 1 ? "the phone has" : "phones have"} been silent for over 10 minutes.
          Payments may not show until it is back; check by hand meanwhile.
        </p>
      )}
      {devices.isPending ? (
        <Spinner className="size-6" />
      ) : devices.error ? (
        <ErrorNotice error={devices.error} />
      ) : devices.data.length === 0 ? (
        <p className="text-sm text-ink-subtle">No phones yet.</p>
      ) : (
        <div className="overflow-x-auto rounded-card border border-line bg-surface">
          <table className="w-full text-left text-sm" data-testid="checker-phones">
            <caption className="sr-only">Payment checker phones</caption>
            <thead className="text-ink-subtle">
              <tr>
                {["Branch", "Phone", "Status", "Last heard from", ""].map((h) => (
                  <th key={h} scope="col" className="px-4 py-2 font-semibold">
                    {h}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {devices.data.map((d) => (
                <tr key={d.id} className={clsx(d.silent && "bg-danger-50")}>
                  <td className="px-4 py-2">{d.branch_name}</td>
                  <td className="px-4 py-2">
                    {d.label}
                    <span className="block text-xs text-ink-subtle">
                      Open {d.opens_at}–{d.closes_at}
                    </span>
                  </td>
                  <td className="px-4 py-2">
                    {d.silent ? (
                      <span className="font-semibold text-danger">Silent</span>
                    ) : (
                      DEVICE_STATUS_LABEL[d.status]
                    )}
                    {d.status === "cancelled" && d.cancel_reason && (
                      <span className="block text-xs text-ink-subtle">{d.cancel_reason}</span>
                    )}
                  </td>
                  <td className="px-4 py-2">
                    {d.last_seen_at ? formatDateTime(d.last_seen_at) : "–"}
                  </td>
                  <td className="space-x-2 px-4 py-2 text-right whitespace-nowrap">
                    {access.approve &&
                      d.status === "proposed" &&
                      d.proposed_by_id !== me.user_id && (
                        <button
                          type="button"
                          className="btn btn-primary"
                          aria-label={`Approve ${d.label}`}
                          disabled={approve.isPending}
                          onClick={() =>
                            approve.mutate(
                              { device: d, idem: newKey() },
                              { onSuccess: setApproval },
                            )
                          }
                        >
                          Approve
                        </button>
                      )}
                    {(access.manage || access.approve) && d.status !== "cancelled" && (
                      <button
                        type="button"
                        className="btn btn-secondary"
                        aria-label={`Cancel ${d.label}`}
                        onClick={() => setCancelling(d)}
                      >
                        Cancel
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {approve.error && <ErrorNotice error={approve.error} />}
      {proposing && <ProposeDialog onClose={() => setProposing(false)} />}
      {approval && <CodeDialog approval={approval} onClose={() => setApproval(null)} />}
      {cancelling && <CancelDialog device={cancelling} onClose={() => setCancelling(null)} />}
    </section>
  );
}

function StoppedSellers() {
  const access = checkerAccess(useCurrentMe());
  const stopped = useStoppedSellers();
  const clear = useClearStop();
  if (!stopped.data?.length) return null;
  return (
    <section aria-labelledby="stopped" className="flex flex-col gap-2">
      <h2 id="stopped" className="text-lg font-bold">
        Sellers stopped
      </h2>
      <p className="text-sm text-ink-subtle">
        Five wrong payment codes today. Ask what happened before letting them try again.
      </p>
      <ul className="flex flex-col gap-2 text-sm" data-testid="stopped-sellers">
        {stopped.data.map((s) => (
          <li key={s.user_id} className="flex items-center justify-between gap-3">
            <span>
              <span className="font-semibold">{s.user_name}</span> at {s.branch_name}:{" "}
              {s.wrong_codes} wrong codes, last at {formatDateTime(s.last_try_at)}
            </span>
            {access.headOf.some((b) => b.id === s.branch_id) && (
              <button
                type="button"
                className="btn btn-secondary"
                disabled={clear.isPending}
                onClick={() =>
                  clear.mutate({ branchId: s.branch_id, userId: s.user_id, idem: newKey() })
                }
              >
                Let {s.user_name} try again
              </button>
            )}
          </li>
        ))}
      </ul>
      {clear.error && <ErrorNotice error={clear.error} />}
    </section>
  );
}

function Senders() {
  const senders = useSenders();
  const write = useWriteSender();
  const [sender, setSender] = useState("");
  const errors = fieldErrors(write.error);
  return (
    <section aria-labelledby="senders" className="flex flex-col gap-2">
      <h2 id="senders" className="text-lg font-bold">
        Approved senders
      </h2>
      <p className="text-sm text-ink-subtle">
        The phones read only these senders' messages. Every other message stays on the phone and is
        never sent.
      </p>
      <ul className="flex flex-wrap gap-2 text-sm" data-testid="checker-senders">
        {senders.data?.map((s) => (
          <li key={s.sender}>
            <button
              type="button"
              className={clsx("btn", s.active ? "btn-secondary" : "btn-ghost line-through")}
              aria-label={`${s.active ? "Stop reading" : "Read"} ${s.sender}`}
              onClick={() => write.mutate({ sender: s.sender, active: !s.active, idem: newKey() })}
            >
              {s.sender}
            </button>
          </li>
        ))}
      </ul>
      <div className="flex items-end gap-2">
        <TextField
          label="Add a sender"
          hint="As the phone shows it, such as the bank's name"
          value={sender}
          onChange={setSender}
          error={errors.sender}
        />
        <button
          type="button"
          className="btn btn-secondary"
          disabled={!sender.trim() || write.isPending}
          onClick={() =>
            write.mutate(
              { sender: sender.trim(), active: true, idem: newKey() },
              { onSuccess: () => setSender("") },
            )
          }
        >
          Add
        </button>
      </div>
    </section>
  );
}

function PatternForm({ onClose }: { onClose: () => void }) {
  const create = useCreatePattern();
  const senders = useSenders();
  const [idem] = useState(newKey);
  const [name, setName] = useState("");
  const [sender, setSender] = useState("MPESA");
  const [kind, setKind] = useState("mpesa_till");
  const [pattern, setPattern] = useState("");
  const [dateOrder, setDateOrder] = useState("dmy");
  const [sample, setSample] = useState("");
  const errors = fieldErrors(create.error);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="Add a message pattern">
      <div className="flex flex-col gap-3">
        <p className="text-sm text-ink-subtle">
          Write it from a real message the branch's phone received, and paste that message below:
          the pattern is saved only if it reads it. Named groups: amount (required), code, account,
          date, time, payer.
        </p>
        <TextField label="Name" value={name} onChange={setName} error={errors.name} required />
        <div className="grid grid-cols-3 gap-3">
          <SelectField
            label="Sender"
            value={sender}
            onChange={setSender}
            options={(senders.data ?? []).map((s) => ({ value: s.sender, label: s.sender }))}
            error={errors.sender}
          />
          <SelectField
            label="Account"
            value={kind}
            onChange={setKind}
            options={[
              { value: "mpesa_till", label: "M-Pesa till" },
              { value: "gulf_bank", label: "Gulf account" },
            ]}
            error={errors.account_kind}
          />
          <SelectField
            label="Dates are"
            value={dateOrder}
            onChange={setDateOrder}
            options={[
              { value: "dmy", label: "Day/month/year" },
              { value: "mdy", label: "Month/day/year" },
              { value: "ymd", label: "Year-month-day" },
            ]}
            error={errors.date_order}
          />
        </div>
        <Field label="Pattern" error={errors.pattern}>
          {(p) => (
            <textarea
              {...p}
              className={clsx(inputClass, "min-h-20 py-2 font-mono text-xs")}
              value={pattern}
              onChange={(e) => setPattern(e.target.value)}
            />
          )}
        </Field>
        <Field label="A real message it must read" error={errors.sample}>
          {(p) => (
            <textarea
              {...p}
              className={clsx(inputClass, "min-h-20 py-2 text-xs")}
              value={sample}
              onChange={(e) => setSample(e.target.value)}
            />
          )}
        </Field>
        {create.error && !Object.keys(errors).length && <ErrorNotice error={create.error} />}
        <button
          type="button"
          className="btn btn-primary"
          disabled={create.isPending}
          onClick={() =>
            create.mutate(
              {
                body: {
                  name,
                  sender,
                  account_kind: kind,
                  pattern,
                  date_order: dateOrder,
                  active: true,
                  sample,
                },
                idem,
              },
              { onSuccess: onClose },
            )
          }
        >
          Save pattern
        </button>
      </div>
    </Dialog>
  );
}

function Patterns() {
  const patterns = usePatterns();
  const [adding, setAdding] = useState(false);
  return (
    <section aria-labelledby="patterns" className="flex flex-col gap-2">
      <div className="flex items-center justify-between gap-3">
        <h2 id="patterns" className="text-lg font-bold">
          Message patterns
        </h2>
        <button type="button" className="btn btn-secondary" onClick={() => setAdding(true)}>
          Add a pattern
        </button>
      </div>
      {patterns.data?.length === 0 && (
        <p className="rounded-card bg-warning-50 px-4 py-3 text-sm" data-testid="no-patterns">
          No patterns yet: every message goes to “Not understood” until one is added from a real
          message the till's or Gulf's phone received.
        </p>
      )}
      <ul className="flex flex-col gap-2 text-sm" data-testid="checker-patterns">
        {patterns.data?.map((p) => (
          <li key={p.id}>
            <span className="font-semibold">{p.name}</span> · {p.sender} ·{" "}
            {ACCOUNT_KIND_LABEL[p.account_kind]}
            {!p.active && " · off"}
            <code className="mt-1 block truncate text-xs text-ink-subtle">{p.pattern}</code>
          </li>
        ))}
      </ul>
      {adding && <PatternForm onClose={() => setAdding(false)} />}
    </section>
  );
}

function NotUnderstood() {
  const unread = useUnread();
  const resolve = useResolveUnread();
  const [notes, setNotes] = useState<Record<string, string>>({});
  return (
    <section aria-labelledby="unread" className="flex flex-col gap-2">
      <h2 id="unread" className="text-lg font-bold">
        Not understood
      </h2>
      {unread.data?.length === 0 && (
        <p className="text-sm text-ink-subtle">
          Nothing waiting. Balances are removed before saving.
        </p>
      )}
      <ul className="flex flex-col gap-3 text-sm" data-testid="checker-unread">
        {unread.data?.map((m) => (
          <li key={m.id} className="rounded-card border border-line p-3">
            <p className="text-xs text-ink-subtle">
              {m.branch_name} · {m.device_label} · {m.sender} · {formatDateTime(m.received_at)}
            </p>
            <p className="mt-1 font-mono text-xs break-words">{m.text}</p>
            <div className="mt-2 flex items-end gap-2">
              <TextField
                label="What was done"
                value={notes[m.id] ?? ""}
                onChange={(v) => setNotes((n) => ({ ...n, [m.id]: v }))}
              />
              <button
                type="button"
                className="btn btn-secondary"
                disabled={!(notes[m.id] ?? "").trim() || resolve.isPending}
                onClick={() =>
                  resolve.mutate({ id: m.id, note: notes[m.id] ?? "", idem: newKey() })
                }
              >
                Dealt with
              </button>
            </div>
          </li>
        ))}
      </ul>
      {resolve.error && <ErrorNotice error={resolve.error} />}
    </section>
  );
}

export function PaymentCheckerPage() {
  const access = checkerAccess(useCurrentMe());
  return (
    <SettingsShell section="checker" crumbs={[{ label: "Payment checker" }]}>
      {!access.read ? (
        <NoAccess what="the payment checker" />
      ) : (
        <div className="mx-auto flex max-w-5xl flex-col gap-8">
          <header>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Payment checker</h1>
            <p className="mt-1">
              One company phone per branch reads the messages Medina's own till and Gulf account
              receive, so a seller can confirm a customer's payment from its code. The phone cannot
              confirm a payment, choose a customer or spend anything.
            </p>
          </header>
          <Phones />
          <StoppedSellers />
          {access.manage && (
            <>
              <Senders />
              <Patterns />
              <NotUnderstood />
            </>
          )}
        </div>
      )}
    </SettingsShell>
  );
}
