//! Customer list (design S1, phone S1p): every customer of the organization, by name, for
//! anyone holding `customers.read` at one branch. Search by name, code or phone; filters
//! for home branch, type, route, status and over-limit live in the URL. Credit shows used
//! of limit with a bar (phase 2); last order arrives with sales orders, so it shows a dash.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Phone, Plus, Search, Users } from "lucide-react";
import { useEffect, useEffectEvent, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { inputClass } from "../../components/Form";
import { useIsPhone } from "../../lib/useMediaQuery";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import {
  useCustomers,
  useDeliveryRoutes,
  type CustomerStatus,
  type CustomerSummary,
  type CustomerType,
} from "./api";
import { UsedBar } from "./CustomerCredit";
import { CustomersShell } from "./CustomersShell";
import { customerPaths, useCustomersHost } from "./host";
import { kes, overBy, usedOfLimit } from "./credit";
import {
  CUSTOMER_ERROR,
  CUSTOMER_STATUSES,
  CUSTOMER_TYPES,
  customerAccess,
  LEVEL_LABEL,
  STATUS_LABEL,
  STATUS_TONE,
  TYPE_LABEL,
} from "./labels";

export interface CustomersSearch {
  q?: string;
  branch?: string;
  type?: CustomerType;
  route?: string;
  status?: CustomerStatus;
  /** Only customers over their credit limit. */
  over?: boolean;
}

const PAGE = 50;
const select =
  "min-h-11 min-w-0 flex-1 basis-36 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

export function CustomersPage(search: CustomersSearch) {
  const me = useCurrentMe();
  const access = customerAccess(me);
  const navigate = useNavigate();
  const paths = customerPaths(useCustomersHost());
  const phone = useIsPhone();
  const [limit, setLimit] = useState(PAGE);
  const list = useCustomers({
    q: search.q,
    branch_id: search.branch,
    customer_type: search.type,
    route_id: search.route,
    status: search.status,
    over_limit: search.over,
    limit,
  });
  const go = (next: CustomersSearch) => {
    setLimit(PAGE);
    void navigate({ to: paths.list, search: { ...search, ...next }, replace: true });
  };
  const items = list.data?.items ?? [];
  const filtered = !!(
    search.q ||
    search.branch ||
    search.type ||
    search.route ||
    search.status ||
    search.over
  );

  return (
    <CustomersShell tab="customers">
      <div className="mx-auto max-w-6xl space-y-5">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Customers</h1>
            <p className="mt-1">
              Pharmacies, clinics and hospitals Medina sells to, at every branch.
            </p>
          </div>
          {access.create && (
            <Link to="/customers/new" className="btn btn-primary">
              <Plus aria-hidden className="size-4" /> New customer
            </Link>
          )}
        </header>

        <Filters search={search} go={go} />

        <section aria-labelledby="customers-heading" className="glass px-5 py-5 sm:px-7">
          <h2 id="customers-heading" className="flex items-center gap-2 text-xl font-bold">
            <Users aria-hidden className="size-5 text-brand-600" /> Customers
          </h2>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} className="mt-3" friendly={CUSTOMER_ERROR} />
          ) : items.length === 0 ? (
            <div className="mt-3 space-y-2">
              <p>{filtered ? "No customers match these filters." : "No customers yet."}</p>
              {filtered && (
                <button type="button" className="btn btn-outline" onClick={() => go(CLEAR)}>
                  Clear filters
                </button>
              )}
            </div>
          ) : (
            <>
              {phone ? <CustomerCards items={items} /> : <CustomerTable items={items} />}
              <p className="mt-3 text-sm text-ink-subtle">
                {items.length} {items.length === 1 ? "customer" : "customers"} shown · filters are
                kept in the page address, so a filtered list can be shared
              </p>
              {list.data?.next_cursor != null && limit < 200 && (
                <button
                  type="button"
                  className="btn btn-outline mt-3 w-full sm:w-auto"
                  disabled={list.isFetching}
                  onClick={() => setLimit((l) => Math.min(200, l + PAGE))}
                >
                  {list.isFetching ? "Loading…" : "Show more"}
                </button>
              )}
            </>
          )}
        </section>
      </div>
    </CustomersShell>
  );
}

const CLEAR: CustomersSearch = {
  q: undefined,
  branch: undefined,
  type: undefined,
  route: undefined,
  status: undefined,
  over: undefined,
};

function Filters({ search, go }: { search: CustomersSearch; go: (s: CustomersSearch) => void }) {
  const me = useCurrentMe();
  const routes = useDeliveryRoutes(search.branch);
  const branches = me.branches.filter((b) => b.branch.active).map((b) => b.branch);
  const [text, setText] = useState(search.q ?? "");
  const [shownQ, setShownQ] = useState(search.q);
  if (search.q !== shownQ) {
    setShownQ(search.q);
    if (!search.q) setText("");
  }
  const commit = useEffectEvent((typed: string) => {
    const q = typed.trim();
    if (q !== (search.q ?? "")) go({ q: q || undefined });
  });
  useEffect(() => {
    const t = setTimeout(() => commit(text), 250);
    return () => clearTimeout(t);
  }, [text]);

  return (
    <form
      role="search"
      aria-label="Customer filters"
      className="flex flex-wrap items-center gap-2.5"
      onSubmit={(e) => {
        e.preventDefault();
        go({ q: text.trim() || undefined });
      }}
    >
      <label className="relative min-w-0 flex-1 basis-64">
        <span className="sr-only">Search customers</span>
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-5 -translate-y-1/2 text-ink"
        />
        <input
          type="search"
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder="Search name, code or phone"
          aria-label="Search customers"
          className={clsx(inputClass, "pl-10")}
        />
      </label>
      {branches.length > 1 && (
        <select
          aria-label="Home branch"
          className={select}
          value={search.branch ?? ""}
          onChange={(e) => go({ branch: e.target.value || undefined, route: undefined })}
        >
          <option value="">All branches</option>
          {branches.map((b) => (
            <option key={b.id} value={b.id}>
              {b.name}
            </option>
          ))}
        </select>
      )}
      <select
        aria-label="Type"
        className={select}
        value={search.type ?? ""}
        onChange={(e) => go({ type: (e.target.value || undefined) as CustomerType | undefined })}
      >
        <option value="">All types</option>
        {CUSTOMER_TYPES.map((t) => (
          <option key={t} value={t}>
            {TYPE_LABEL[t]}
          </option>
        ))}
      </select>
      <select
        aria-label="Route"
        className={select}
        value={search.route ?? ""}
        onChange={(e) => go({ route: e.target.value || undefined })}
      >
        <option value="">All routes</option>
        {(routes.data?.items ?? []).map((r) => (
          <option key={r.id} value={r.id}>
            {r.code} {r.name}
          </option>
        ))}
      </select>
      <select
        aria-label="Status"
        className={select}
        value={search.status ?? ""}
        onChange={(e) =>
          go({ status: (e.target.value || undefined) as CustomerStatus | undefined })
        }
      >
        <option value="">All statuses</option>
        {CUSTOMER_STATUSES.map((s) => (
          <option key={s} value={s}>
            {STATUS_LABEL[s]}
          </option>
        ))}
      </select>
      <label className="flex min-h-11 items-center gap-2 font-semibold">
        <input
          type="checkbox"
          className="size-4 accent-brand-600"
          checked={!!search.over}
          onChange={(e) => go({ over: e.target.checked || undefined })}
        />
        Over limit
      </label>
    </form>
  );
}

/** Design S1 "Credit used / limit": the figures, a bar, and how far over. */
function CreditCell({ credit }: { credit: CustomerSummary["credit"] }) {
  const over = overBy(credit);
  return (
    <>
      <span className={clsx(credit.credit_limit == null && "text-ink-subtle")}>
        {usedOfLimit(credit)}
      </span>
      <UsedBar credit={credit} />
      {over && (
        <span className="mt-0.5 block text-xs font-semibold text-danger">
          Over limit by {kes(over)}
        </span>
      )}
    </>
  );
}

export function CustomerStatusPill({ status }: { status: CustomerStatus }) {
  return (
    <span className={clsx("chip shrink-0 px-2.5 py-0.5 text-xs", STATUS_TONE[status])}>
      {STATUS_LABEL[status]}
    </span>
  );
}

function CustomerTable({ items }: { items: CustomerSummary[] }) {
  const paths = customerPaths(useCustomersHost());
  const th = "px-3 py-2";
  return (
    <div className="mt-3 overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[58rem] border-collapse text-sm">
        <caption className="sr-only">Customers by name</caption>
        <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
          <tr>
            <th scope="col" className={th}>
              Code
            </th>
            <th scope="col" className={th}>
              Name
            </th>
            <th scope="col" className={th}>
              Type
            </th>
            <th scope="col" className={th}>
              Town · route
            </th>
            <th scope="col" className={th}>
              Home branch
            </th>
            <th scope="col" className={th}>
              Price level
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Credit used / limit
            </th>
            <th scope="col" className={th}>
              Status
            </th>
            <th scope="col" className={th}>
              Last order
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((c) => (
            <tr key={c.id} className="hover:bg-brand-50/40">
              <td className="px-3 py-2.5 whitespace-nowrap tabular-nums">{c.code}</td>
              <td className="px-3 py-2.5">
                <Link to={paths.detail} params={{ customerId: c.id }} className="font-semibold">
                  {c.name}
                </Link>
                {c.primary_phone && (
                  <span className="block text-xs text-ink-subtle">{c.primary_phone}</span>
                )}
              </td>
              <td className="px-3 py-2.5">{TYPE_LABEL[c.customer_type]}</td>
              <td className="px-3 py-2.5">
                {[c.town, c.route_code ? `${c.route_code} ${c.route_name ?? ""}`.trim() : null]
                  .filter(Boolean)
                  .join(" · ") || "—"}
              </td>
              <td className="px-3 py-2.5">{c.home_branch_name ?? "All branches"}</td>
              <td className="px-3 py-2.5">{LEVEL_LABEL[c.price_level]}</td>
              <td className="px-3 py-2.5 text-right tabular-nums">
                <CreditCell credit={c.credit} />
              </td>
              <td className="px-3 py-2.5">
                <CustomerStatusPill status={c.status} />
                {c.status_reason && (
                  <span className="mt-0.5 block max-w-56 truncate text-xs text-ink-subtle">
                    {c.status_reason}
                  </span>
                )}
              </td>
              <td className="px-3 py-2.5 whitespace-nowrap">
                {c.last_order_at ? formatDate(c.last_order_at.slice(0, 10)) : "—"}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function CustomerCards({ items }: { items: CustomerSummary[] }) {
  const paths = customerPaths(useCustomersHost());
  return (
    <ul aria-label="Customers by name" className="mt-3 divide-y divide-line">
      {items.map((c) => (
        <li key={c.id} className="py-3">
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <Link to={paths.detail} params={{ customerId: c.id }} className="font-semibold">
                {c.name}
              </Link>
              <p className="text-sm text-ink-subtle">
                {c.code} · {TYPE_LABEL[c.customer_type]} · {c.home_branch_name ?? "All branches"}
              </p>
              {(c.town || c.route_code) && (
                <p className="text-sm">{[c.town, c.route_code].filter(Boolean).join(" · ")}</p>
              )}
            </div>
            <CustomerStatusPill status={c.status} />
          </div>
          {c.credit.credit_limit != null && (
            <div className="mt-1.5 text-sm tabular-nums">
              <CreditCell credit={c.credit} />
            </div>
          )}
          {c.primary_phone && (
            <a
              href={`tel:${c.primary_phone.replace(/\s/g, "")}`}
              className="mt-2 inline-flex items-center gap-1.5 text-sm font-semibold text-brand-700"
            >
              <Phone aria-hidden className="size-4" /> {c.primary_phone}
            </a>
          )}
        </li>
      ))}
    </ul>
  );
}
