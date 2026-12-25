//! One customer (design S2, phone S2p), the hub of plan `customer-hub` (BD-56): the header
//! reads `/customers/{id}/summary` (status, terms, credit figures, licence warning, quick
//! actions), then the tabs the registry (`customerTabs.ts`) shows this user: Overview (S2a:
//! contacts kept one at a time, delivery addresses, notes), Pricing (S2d), Credit (S2e, with
//! CR2's detail for finance), Documents and History (S2f). Orders and Calls & callbacks join
//! when their modules are built. Hold, release, block and unblock need a reason (design ST
//! states for a stale version).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { MapPin, Pencil, Phone, Plus, ScrollText } from "lucide-react";
import { Suspense, useState, type ReactNode } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass } from "../../components/Form";
import { useCurrentMe } from "../me/MeContext";
import { formatDateTime } from "../products/labels";
import { Facts, Loading } from "../products/ProductsShell";
import {
  useCustomer,
  useCustomerHistory,
  useSetCustomerStatus,
  type Customer,
  type CustomerStatus,
} from "./api";
import * as SalesLazy from "../sales/lazy";
import { salesAccess } from "../sales/orders";
import * as TelesalesLazy from "../telesales/lazy";
import { telesalesAccess } from "../telesales/telesales";
import { ContactsPanel } from "./ContactsPanel";
import { LicencePill } from "./CustomerChip";
import { AccountTab } from "./CustomerAccount";
import { CustomerMoneyPanel } from "./CustomerMoney";
import { AutoHoldBadge } from "./CustomerChip";
import { CreditStrip, CreditTab } from "./CustomerCredit";
import { CustomerDocuments } from "./CustomerDocuments";
import { CustomerPricing } from "./CustomerPricing";
import { tabToShow, visibleTabs, type CustomerTabDef } from "./customerTabs";
import { useCustomerSummary, type CustomerHubSummary } from "./hubApi";
import { StaleNotice } from "./StaleNotice";
import { CustomerStatusPill } from "./CustomersPage";
import { CustomersShell } from "./CustomersShell";
import { customerPaths, useCustomersHost } from "./host";
import {
  CUSTOMER_ERROR,
  customerAccess,
  daysLabel,
  historyLabel,
  LEVEL_LABEL,
  statusActions,
  TERMS_LABEL,
  TYPE_LABEL,
  type CustomerTab,
} from "./labels";

export function CustomerPage({ id, tab = "overview" }: { id: string; tab?: CustomerTab }) {
  const customer = useCustomer(id);
  const paths = customerPaths(useCustomersHost());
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
          <Link to={paths.list} className="btn btn-outline">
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
  tab: asked,
  onReload,
}: {
  customer: Customer;
  tab: CustomerTab;
  onReload: () => void;
}) {
  const me = useCurrentMe();
  const access = customerAccess(me);
  const summary = useCustomerSummary(c.id);
  const tabs = visibleTabs(me);
  const tab = tabToShow(asked, tabs);
  const reload = () => {
    onReload();
    void summary.refetch();
  };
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
        <Header customer={c} summary={summary.data} actions={actions} onAction={setChanging} />
        <Tabs customer={c} tab={tab} tabs={tabs} summary={summary.data} />
        {tab === "overview" && (
          <Overview
            customer={c}
            canEdit={access.edit(c.home_branch_id ?? null)}
            onReload={reload}
          />
        )}
        {tab === "orders" && (
          <Suspense fallback={<Loading />}>
            <SalesLazy.CustomerOrders customerId={c.id} />
          </Suspense>
        )}
        {tab === "calls" && (
          <Suspense fallback={<Loading />}>
            <TelesalesLazy.CustomerCalls customer={{ id: c.id, name: c.name }} />
          </Suspense>
        )}
        {tab === "pricing" && <CustomerPricing customer={c} />}
        {tab === "credit" && <CustomerMoneyPanel customer={c} />}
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
        {tab === "documents" && (
          <CustomerDocuments customer={c} canUpload={access.edit(c.home_branch_id ?? null)} />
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
          onReload={reload}
        />
      )}
    </CustomersShell>
  );
}

// ------------------------------------------------------------------- header

function Header({
  customer: c,
  summary,
  actions,
  onAction,
}: {
  customer: Customer;
  /** The summary once loaded; until then the customer record's own credit figures. */
  summary: CustomerHubSummary | undefined;
  actions: StatusAction[];
  onAction: (a: StatusAction) => void;
}) {
  const me = useCurrentMe();
  const paths = customerPaths(useCustomersHost());
  const access = customerAccess(me);
  const home = c.home_branch_id ?? null;

  return (
    <header className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
      <div className="flex flex-col gap-3 lg:flex-row lg:items-start lg:justify-between">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">{c.name}</h1>
            <CustomerStatusPill status={c.status} />
            {c.status === "on_hold" && c.status_source === "credit_rule" && <AutoHoldBadge />}
            {summary && (
              <LicencePill status={summary.licence_status} daysLeft={summary.licence_days_left} />
            )}
            {c.document_style === "plain" && (
              <span
                className="chip bg-line/60 px-2.5 py-0.5 text-xs text-ink-muted"
                title="Quotations, order confirmations and share texts carry no Medina branding (BD-58)"
              >
                Plain documents
              </span>
            )}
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
        <CreditStrip credit={summary?.credit ?? c.credit} walkIn={c.customer_type === "walk_in"} />
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t border-line pt-3">
        {salesAccess(me).createSites.length > 0 && c.status !== "blocked" && (
          <Link to="/sales/orders/new" search={{ customer: c.id }} className="btn btn-ghost px-3">
            <Plus aria-hidden className="size-4" /> New order
          </Link>
        )}
        {telesalesAccess(me).any && (
          <>
            <Link to="/telesales" search={{ customer: c.id }} className="btn btn-ghost px-3">
              <Phone aria-hidden className="size-4" /> Log call
            </Link>
            <Link
              to={paths.detail}
              params={{ customerId: c.id }}
              search={{ tab: "calls" }}
              className="btn btn-ghost px-3"
            >
              Schedule callback
            </Link>
          </>
        )}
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
        {to === "active" &&
          customer.status === "on_hold" &&
          customer.status_source === "credit_rule" && (
            <p className="rounded-control bg-violet-50 px-3 py-2 text-sm text-violet-700">
              The credit rules put this customer on hold. Releasing doesn&apos;t clear the rules:
              within the grace days only a new fact holds the customer again.
            </p>
          )}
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

// ------------------------------------------------------------------- tabs

function Tabs({
  customer,
  tab,
  tabs,
  summary,
}: {
  customer: Customer;
  tab: CustomerTab;
  tabs: CustomerTabDef[];
  summary: CustomerHubSummary | undefined;
}) {
  const paths = customerPaths(useCustomersHost());
  return (
    <nav aria-label="Customer sections" className="min-w-0">
      <ul className="flex [scrollbar-width:none] overflow-x-auto border-b border-line">
        {tabs.map(({ id: t, label, count }) => {
          const on = tab === t;
          const n = summary && count ? count(summary) : null;
          return (
            <li key={t} className="shrink-0">
              <Link
                to={paths.detail}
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
                {label}
                {n != null && n > 0 && (
                  // The tab's name stays its label; the count is for the eye.
                  <span
                    aria-hidden
                    className="chip ml-1.5 bg-line/60 px-1.5 py-0 text-xs text-ink-muted"
                  >
                    {n}
                  </span>
                )}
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

function Overview({
  customer: c,
  canEdit,
  onReload,
}: {
  customer: Customer;
  canEdit: boolean;
  onReload: () => void;
}) {
  const expires = c.ppb_licence_expires_on;
  return (
    <div className="flex flex-wrap items-start gap-5">
      <div className="flex min-w-0 flex-[999_1_36rem] flex-col gap-5">
        <section aria-labelledby="panel-contacts" className="glass px-5 py-5 sm:px-7">
          <ContactsPanel
            customer={c}
            canEdit={canEdit}
            onReload={onReload}
            heading={(actions) => (
              <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
                <h2 id="panel-contacts" className="flex items-center gap-2 text-xl font-bold">
                  <Phone aria-hidden className="size-5 text-brand-600" /> Contacts
                  <span className="text-base font-normal text-ink-subtle">
                    ({c.contacts.length})
                  </span>
                </h2>
                {actions}
              </div>
            )}
          />
        </section>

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
            ["Licence valid until", expires ? expires : "Not recorded"],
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
