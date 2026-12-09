//! One customer (design S2, phone S2p): the header with status, terms and quick actions,
//! then the tabs. Overview (S2a: contacts by purpose, delivery addresses, notes), Credit (S2e,
//! with CR2's detail for finance), Pricing (S2d) and History (S2f) work now; Orders and
//! Calls & callbacks say what they arrive with. The header carries the credit summary.
//! Hold, release, block and unblock need a reason (design ST states for a stale version).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Mail, MapPin, Pencil, Phone, ScrollText, Star } from "lucide-react";
import { useState, type ReactNode } from "react";
import type { ApiError } from "../../api/client";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass } from "../../components/Form";
import { useIsPhone } from "../../lib/useMediaQuery";
import { useCurrentMe } from "../me/MeContext";
import { formatDateTime } from "../products/labels";
import { Facts, Loading, PhasePlaceholder } from "../products/ProductsShell";
import {
  useCustomer,
  useCustomerHistory,
  useSetCustomerStatus,
  type Customer,
  type CustomerStatus,
} from "./api";
import { financeAccess } from "../finance/finance";
import { AccountTab } from "./CustomerAccount";
import { CreditStrip, CreditTab } from "./CustomerCredit";
import { CustomerPricing } from "./CustomerPricing";
import { CustomerStatusPill } from "./CustomersPage";
import { CustomersShell } from "./CustomersShell";
import {
  CUSTOMER_ERROR,
  CUSTOMER_TABS,
  customerAccess,
  daysLabel,
  historyLabel,
  LEVEL_LABEL,
  PURPOSE_LABEL,
  statusActions,
  TERMS_LABEL,
  TAB_LABEL,
  TYPE_LABEL,
  type CustomerTab,
} from "./labels";

export function CustomerPage({ id, tab = "overview" }: { id: string; tab?: CustomerTab }) {
  const customer = useCustomer(id);
  if (customer.isPending) {
    return (
      <CustomersShell tab="customers" crumbs={[{ label: "Customer" }]}>
        <Loading />
      </CustomersShell>
    );
  }
  if (customer.error) {
    return (
      <CustomersShell tab="customers" crumbs={[{ label: "Customer" }]}>
        <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
          <h1 className="text-xl font-bold">
            {customer.error.status === 404 ? "Customer not found" : "Couldn't load this customer"}
          </h1>
          <ErrorNotice error={customer.error} friendly={CUSTOMER_ERROR} />
          <Link to="/customers" className="btn btn-outline">
            Back to customers
          </Link>
        </div>
      </CustomersShell>
    );
  }
  return (
    <CustomerView customer={customer.data} tab={tab} onReload={() => void customer.refetch()} />
  );
}

type StatusAction = { to: CustomerStatus; label: string };

function CustomerView({
  customer: c,
  tab,
  onReload,
}: {
  customer: Customer;
  tab: CustomerTab;
  onReload: () => void;
}) {
  const me = useCurrentMe();
  const access = customerAccess(me);
  const actions = statusActions(c.status, {
    hold: access.hold(c.home_branch_id ?? null),
    block: access.block,
  });
  const [changing, setChanging] = useState<StatusAction | null>(null);
  // Design CR2 "Hold / release": the hold actions only; blocking stays in the header.
  const holds = c.status === "blocked" ? [] : actions.filter((a) => a.to !== "blocked");
  return (
    <CustomersShell tab="customers" crumbs={[{ label: c.name }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <Header customer={c} actions={actions} onAction={setChanging} />
        <Tabs customer={c} tab={tab} />
        {tab === "overview" && <Overview customer={c} />}
        {tab === "orders" && (
          <PhasePlaceholder
            title="Orders"
            note="Arrives with sales orders: this customer's orders and their status will show here."
          />
        )}
        {tab === "calls" && (
          <PhasePlaceholder
            title="Calls & callbacks"
            note="Arrives with telesales: call history and open callbacks will show here."
          />
        )}
        {tab === "pricing" && <CustomerPricing customer={c} />}
        {tab === "credit" && (
          <CreditTab
            customer={c}
            statusControls={
              holds.length > 0
                ? holds.map((a) => (
                    <button
                      key={a.to + a.label}
                      type="button"
                      className="btn btn-outline"
                      onClick={() => setChanging(a)}
                    >
                      {a.label}
                    </button>
                  ))
                : undefined
            }
          />
        )}
        {tab === "account" && <AccountTab customer={c} />}
        {tab === "history" && <History customerId={c.id} />}
      </div>
      {changing && (
        <StatusDialog
          customer={c}
          to={changing.to}
          label={changing.label}
          onClose={() => setChanging(null)}
          onReload={onReload}
        />
      )}
    </CustomersShell>
  );
}

// ------------------------------------------------------------------- header

const LATER = "Arrives with sales orders";

function Header({
  customer: c,
  actions,
  onAction,
}: {
  customer: Customer;
  actions: StatusAction[];
  onAction: (a: StatusAction) => void;
}) {
  const me = useCurrentMe();
  const access = customerAccess(me);
  const home = c.home_branch_id ?? null;

  return (
    <header className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
      <div className="flex flex-col gap-3 lg:flex-row lg:items-start lg:justify-between">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">{c.name}</h1>
            <CustomerStatusPill status={c.status} />
            {c.synthetic && (
              <span className="chip bg-line/60 px-2.5 py-0.5 text-xs text-ink-muted">
                Sample data
              </span>
            )}
          </div>
          <p className="mt-1">
            {[
              c.code,
              TYPE_LABEL[c.customer_type],
              c.home_branch_name ? `Home branch ${c.home_branch_name}` : "Every branch",
              `Price level ${LEVEL_LABEL[c.price_level]}`,
              TERMS_LABEL[c.payment_terms],
            ].join(" · ")}
          </p>
          {c.status !== "active" && c.status_reason && (
            <p className="mt-1 text-sm font-semibold text-warning">
              {c.status === "blocked" ? "Blocked" : "On hold"}: {c.status_reason}
            </p>
          )}
        </div>
        <div className="flex flex-wrap gap-2">
          {access.edit(home) && (
            <Link
              to="/customers/$customerId/edit"
              params={{ customerId: c.id }}
              className="btn btn-outline"
            >
              <Pencil aria-hidden className="size-4" /> Edit
            </Link>
          )}
          {actions.map((a) => (
            <button
              key={a.to + a.label}
              type="button"
              className={a.to === "blocked" ? "btn btn-danger-outline" : "btn btn-outline"}
              onClick={() => onAction(a)}
            >
              {a.label}
            </button>
          ))}
        </div>
      </div>
      <div className="border-t border-line pt-3">
        <CreditStrip customer={c} />
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t border-line pt-3">
        {["New order", "Log call", "Schedule callback"].map((label) => (
          <button key={label} type="button" className="btn btn-ghost px-3" disabled title={LATER}>
            {label}
          </button>
        ))}
      </div>
    </header>
  );
}

function StatusDialog({
  customer,
  to,
  label,
  onClose,
  onReload,
}: {
  customer: Customer;
  to: CustomerStatus;
  label: string;
  onClose: () => void;
  onReload: () => void;
}) {
  const change = useSetCustomerStatus(customer.id);
  const [reason, setReason] = useState("");
  const [missing, setMissing] = useState(false);
  const stale = change.error?.code === "VERSION_CONFLICT";
  const effect: Record<CustomerStatus, string> = {
    on_hold:
      "On hold: new orders can be saved as drafts but not confirmed. Orders already confirmed still go out unless they are cancelled.",
    blocked: "Blocked: no new orders until the customer is unblocked.",
    active: "The customer can order again.",
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`${label}: ${customer.name}`}
      description={effect[to]}
    >
      <form
        className="space-y-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (!reason.trim()) {
            setMissing(true);
            return;
          }
          change.mutate(
            { status: to, reason: reason.trim(), expected_version: customer.version },
            { onSuccess: onClose },
          );
        }}
      >
        <Field label="Reason (required)" error={missing ? "Give a reason." : undefined}>
          {(p) => (
            <textarea
              {...p}
              className={clsx(inputClass, "min-h-24 py-2")}
              value={reason}
              maxLength={500}
              onChange={(e) => {
                setReason(e.target.value);
                setMissing(false);
              }}
            />
          )}
        </Field>
        {stale ? (
          <StaleNotice
            onReload={() => {
              onReload();
              onClose();
            }}
          />
        ) : (
          <ErrorNotice error={change.error} friendly={CUSTOMER_ERROR} />
        )}
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            className={to === "blocked" ? "btn btn-danger-outline" : "btn btn-primary"}
            disabled={change.isPending}
          >
            {change.isPending ? "Saving…" : label}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

/** Design ST "stale edit": someone else changed the customer first. */
export function StaleNotice({ onReload, error }: { onReload: () => void; error?: ApiError }) {
  return (
    <div
      role="alert"
      className="flex flex-col gap-2 rounded-control bg-warning-50 px-4 py-3 text-sm text-warning sm:flex-row sm:items-center sm:justify-between"
    >
      <p className="font-semibold">
        Someone changed this customer. Reload to see their changes.
        {error?.requestId && (
          <span className="block text-xs font-normal text-ink-subtle">
            request {error.requestId}
          </span>
        )}
      </p>
      <button type="button" className="btn btn-outline shrink-0" onClick={onReload}>
        Reload
      </button>
    </div>
  );
}

// ------------------------------------------------------------------- tabs

function Tabs({ customer, tab }: { customer: Customer; tab: CustomerTab }) {
  // The Account tab (F9a) is finance's: the ledger behind the balance.
  const books = financeAccess(useCurrentMe()).read;
  return (
    <nav aria-label="Customer sections" className="min-w-0">
      <ul className="flex [scrollbar-width:none] overflow-x-auto border-b border-line">
        {CUSTOMER_TABS.filter((t) => t !== "account" || books).map((t) => {
          const on = tab === t;
          return (
            <li key={t} className="shrink-0">
              <Link
                to="/customers/$customerId"
                params={{ customerId: customer.id }}
                search={{ tab: t === "overview" ? undefined : t }}
                replace
                aria-current={on ? "page" : undefined}
                className={clsx(
                  "-mb-px inline-flex min-h-11 items-center border-b-2 px-3 font-semibold whitespace-nowrap transition",
                  on
                    ? "border-brand-600 text-brand-700"
                    : "border-transparent text-ink-muted hover:border-line hover:text-brand-700",
                )}
              >
                {TAB_LABEL[t]}
              </Link>
            </li>
          );
        })}
      </ul>
    </nav>
  );
}

function Panel({ title, icon, children }: { title: string; icon: ReactNode; children: ReactNode }) {
  const id = `panel-${title.toLowerCase().replace(/\W+/g, "-")}`;
  return (
    <section aria-labelledby={id} className="glass px-5 py-5 sm:px-7">
      <h2 id={id} className="mb-3 flex items-center gap-2 text-xl font-bold">
        {icon} {title}
      </h2>
      {children}
    </section>
  );
}

function Overview({ customer: c }: { customer: Customer }) {
  const phone = useIsPhone();
  const td = "px-3 py-2.5";
  return (
    <div className="flex flex-wrap items-start gap-5">
      <div className="flex min-w-0 flex-[999_1_36rem] flex-col gap-5">
        <Panel title="Contacts" icon={<Phone aria-hidden className="size-5 text-brand-600" />}>
          {c.contacts.length === 0 ? (
            <p className="text-sm text-ink-subtle">No contacts recorded.</p>
          ) : phone ? (
            <ul className="divide-y divide-line">
              {c.contacts.map((k, i) => (
                <li key={i} className="py-2.5">
                  <p className="font-semibold text-ink">
                    {k.name}{" "}
                    <span className="text-sm font-normal text-ink-subtle">
                      · {PURPOSE_LABEL[k.purpose]}
                      {k.is_primary && " · primary"}
                    </span>
                  </p>
                  {k.phone && (
                    <a href={`tel:${k.phone_normalized ?? k.phone}`} className="link text-sm">
                      {k.phone}
                    </a>
                  )}
                  {k.email && <p className="text-sm">{k.email}</p>}
                </li>
              ))}
            </ul>
          ) : (
            <div className="overflow-x-auto rounded-control border border-line">
              <table className="w-full min-w-[36rem] border-collapse text-sm">
                <caption className="sr-only">Contacts</caption>
                <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
                  <tr>
                    <th scope="col" className="px-3 py-2">
                      Name
                    </th>
                    <th scope="col" className="px-3 py-2">
                      Purpose
                    </th>
                    <th scope="col" className="px-3 py-2">
                      Phone
                    </th>
                    <th scope="col" className="px-3 py-2">
                      Email
                    </th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {c.contacts.map((k, i) => (
                    <tr key={i}>
                      <td className={clsx(td, "font-semibold text-ink")}>{k.name}</td>
                      <td className={td}>
                        {PURPOSE_LABEL[k.purpose]}
                        {k.is_primary && (
                          <span className="chip ml-2 bg-brand-50 px-2 py-0.5 text-xs text-brand-700">
                            <Star aria-hidden className="size-3" /> Primary
                          </span>
                        )}
                      </td>
                      <td className={td}>{k.phone ?? "—"}</td>
                      <td className={td}>
                        {k.email ? (
                          <span className="inline-flex items-center gap-1">
                            <Mail aria-hidden className="size-3.5" /> {k.email}
                          </span>
                        ) : (
                          "—"
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Panel>

        <Panel
          title="Delivery addresses"
          icon={<MapPin aria-hidden className="size-5 text-brand-600" />}
        >
          {c.addresses.length === 0 ? (
            <p className="text-sm text-ink-subtle">
              No delivery addresses. Collects at the branch.
            </p>
          ) : (
            <ul className="divide-y divide-line">
              {c.addresses.map((a, i) => (
                <li
                  key={i}
                  className="flex flex-col gap-1 py-2.5 sm:flex-row sm:items-start sm:justify-between"
                >
                  <div className="min-w-0">
                    <p className="font-semibold text-ink">
                      {a.label}
                      {a.is_default && (
                        <span className="chip ml-2 bg-brand-50 px-2 py-0.5 text-xs text-brand-700">
                          Default
                        </span>
                      )}
                    </p>
                    <p className="text-sm">{[a.address, a.town].filter(Boolean).join(", ")}</p>
                  </div>
                  <p className="text-sm sm:text-right">
                    {a.route_code ? `${a.route_code} ${a.route_name ?? ""}`.trim() : "No route"}
                    {a.delivery_days.length > 0 && (
                      <span className="block text-ink-subtle">{daysLabel(a.delivery_days)}</span>
                    )}
                  </p>
                </li>
              ))}
            </ul>
          )}
        </Panel>

        <Panel title="Notes" icon={<ScrollText aria-hidden className="size-5 text-brand-600" />}>
          {c.notes ? (
            <p className="whitespace-pre-line">{c.notes}</p>
          ) : (
            <p className="text-sm text-ink-subtle">No notes.</p>
          )}
        </Panel>
      </div>
      <aside className="glass min-w-0 flex-[1_1_18rem] px-5 py-5">
        <h2 className="mb-3 text-lg font-bold">At a glance</h2>
        <Facts
          rows={[
            ["Customer since", formatDateTime(c.created_at)],
            ["KRA PIN", c.kra_pin ?? "Not recorded"],
            ["PPB licence", c.ppb_licence ?? "Not recorded"],
            ["Previous system code", c.legacy_code ?? "—"],
            ["Last changed", formatDateTime(c.updated_at)],
          ]}
        />
      </aside>
    </div>
  );
}

function History({ customerId }: { customerId: string }) {
  const me = useCurrentMe();
  const history = useCustomerHistory(customerId);
  const events = history.data?.items ?? [];
  return (
    <Panel title="History" icon={<ScrollText aria-hidden className="size-5 text-brand-600" />}>
      {history.isPending ? (
        <Loading />
      ) : history.error ? (
        <ErrorNotice error={history.error} />
      ) : events.length === 0 ? (
        <p className="text-sm text-ink-subtle">No recorded changes.</p>
      ) : (
        <ol
          aria-label="Customer history"
          className="relative space-y-4 border-l-2 border-line pl-5"
        >
          {events.map((e) => (
            <li key={e.id} className="relative">
              <span
                aria-hidden
                className="absolute top-1.5 -left-[1.6rem] size-3 rounded-full bg-brand-500 ring-4 ring-white"
              />
              <p className="font-semibold text-ink">{historyLabel(e.action)}</p>
              <p className="text-sm">
                {formatDateTime(e.occurred_at)} ·{" "}
                {e.actor_user_id === me.user_id ? "you" : (e.actor_label ?? "another user")}
              </p>
              {e.reason && <p className="mt-1 text-sm italic">“{e.reason}”</p>}
            </li>
          ))}
        </ol>
      )}
    </Panel>
  );
}
