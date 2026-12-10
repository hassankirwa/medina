//! Customers → Credit control (design CR1, reduced; plan `sales-customers` phase 2): every
//! customer's limit, recorded balance and age bands, for finance and the director (BD-51).
//! Balances come from the current accounts system by hand or by file until Medina keeps
//! invoices (BD-48), so there is no "average days to pay" yet. Filters live in the URL.
//! The section's own tabs lead to limit requests and balance uploads.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Scale } from "lucide-react";
import type { ReactNode } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { Loading, NoAccess } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import type { CustomerStatus } from "./api";
import { UsedBar } from "./CustomerCredit";
import { CustomerStatusPill } from "./CustomersPage";
import { CustomersShell } from "./CustomersShell";
import { BANDS, CREDIT_ERROR, creditAccess, kes, overBy, plain } from "./credit";
import { useCreditControl, type CreditControlRow } from "./creditApi";
import { CUSTOMER_STATUSES, STATUS_LABEL } from "./labels";

export interface CreditControlSearch {
  branch?: string;
  status?: CustomerStatus;
  over?: boolean;
  overdue?: boolean;
}

export type CreditSection = "control" | "requests" | "uploads";

/** The credit section's frame: the customers shell, its own tabs, and BD-51's access check. */
export function CreditShell({
  section,
  crumbs,
  children,
}: {
  section: CreditSection;
  crumbs?: Array<{ label: string; to?: string }>;
  children: ReactNode;
}) {
  const me = useCurrentMe();
  const access = creditAccess(me);
  const links: Array<{ to: string; label: string; key: CreditSection }> = [
    { to: "/customers/credit", label: "Credit control", key: "control" },
    { to: "/customers/credit/requests", label: "Limit requests", key: "requests" },
    { to: "/customers/credit/uploads", label: "Balance uploads", key: "uploads" },
  ];
  return (
    <CustomersShell
      tab="credit"
      crumbs={[{ label: "Credit control", to: "/customers/credit" }, ...(crumbs ?? [])]}
    >
      {access.detail ? (
        <div className="mx-auto flex max-w-6xl flex-col gap-5">
          <nav aria-label="Credit sections">
            <ul className="flex flex-wrap gap-2">
              {links.map((l) => (
                <li key={l.key}>
                  <Link
                    to={l.to as "/customers/credit"}
                    aria-current={section === l.key ? "page" : undefined}
                    className={clsx(
                      "chip border px-3 py-1.5 font-semibold",
                      section === l.key
                        ? "border-brand-600 bg-brand-50 text-brand-700"
                        : "border-line bg-white text-ink hover:text-brand-700",
                    )}
                  >
                    {l.label}
                  </Link>
                </li>
              ))}
            </ul>
          </nav>
          {children}
        </div>
      ) : (
        <NoAccess what="Credit control" />
      )}
    </CustomersShell>
  );
}

const select =
  "min-h-11 min-w-0 flex-1 basis-36 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

export function CreditControlPage(search: CreditControlSearch) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const list = useCreditControl({
    branch_id: search.branch,
    status: search.status,
    over_limit: search.over,
    overdue_30_plus: search.overdue,
  });
  const go = (next: CreditControlSearch) =>
    void navigate({ to: "/customers/credit", search: { ...search, ...next }, replace: true });
  const branches = me.branches.filter((b) => b.branch.active).map((b) => b.branch);
  const items = list.data?.items ?? [];
  const filtered = !!(search.branch || search.status || search.over || search.overdue);

  return (
    <CreditShell section="control">
      <header className="min-w-0">
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Credit control</h1>
        <p className="mt-1 max-w-3xl text-ink-subtle">
          Limits, balances and how overdue they are. Balances are as recorded from the current
          accounts system, by hand or by file; each shows its date. Used = balance + confirmed
          orders not yet invoiced.
        </p>
      </header>

      <form
        role="search"
        aria-label="Credit filters"
        className="flex flex-wrap items-center gap-2.5"
        onSubmit={(e) => e.preventDefault()}
      >
        {branches.length > 1 && (
          <select
            aria-label="Home branch"
            className={select}
            value={search.branch ?? ""}
            onChange={(e) => go({ branch: e.target.value || undefined })}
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
        <label className="flex min-h-11 items-center gap-2 font-semibold">
          <input
            type="checkbox"
            className="size-4 accent-brand-600"
            checked={!!search.overdue}
            onChange={(e) => go({ overdue: e.target.checked || undefined })}
          />
          Overdue 30+ days
        </label>
      </form>

      <section aria-labelledby="control-heading" className="glass px-5 py-5 sm:px-7">
        <h2 id="control-heading" className="flex items-center gap-2 text-xl font-bold">
          <Scale aria-hidden className="size-5 text-brand-600" /> Customers on credit
        </h2>
        {list.isPending ? (
          <Loading />
        ) : list.error ? (
          <ErrorNotice error={list.error} className="mt-3" friendly={CREDIT_ERROR} />
        ) : items.length === 0 ? (
          <div className="mt-3 space-y-2">
            <p>{filtered ? "No customers match these filters." : "No customers yet."}</p>
            {filtered && (
              <button
                type="button"
                className="btn btn-outline"
                onClick={() =>
                  go({ branch: undefined, status: undefined, over: undefined, overdue: undefined })
                }
              >
                Clear filters
              </button>
            )}
          </div>
        ) : (
          <>
            <Totals items={items} />
            <ControlTable items={items} />
          </>
        )}
      </section>
    </CreditShell>
  );
}

function Totals({ items }: { items: CreditControlRow[] }) {
  const over = items.filter((r) => r.credit.over_limit).length;
  const held = items.filter((r) => r.status !== "active").length;
  const waiting = items.filter((r) => r.credit.pending_limit_request).length;
  const tile = "min-w-0 flex-1 basis-40 rounded-card border border-line bg-white px-4 py-3";
  return (
    <ul className="mt-3 flex flex-wrap gap-3" aria-label="Summary">
      <li className={tile}>
        <p className="text-2xl font-extrabold">{over}</p>
        <p className="text-sm text-ink-subtle">Over limit</p>
      </li>
      <li className={tile}>
        <p className="text-2xl font-extrabold">{held}</p>
        <p className="text-sm text-ink-subtle">On hold or blocked</p>
      </li>
      <li className={tile}>
        <p className="text-2xl font-extrabold">{waiting}</p>
        <p className="text-sm text-ink-subtle">Limit requests waiting</p>
      </li>
    </ul>
  );
}

function ControlTable({ items }: { items: CreditControlRow[] }) {
  const th = "px-3 py-2";
  return (
    <div className="mt-4 overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[64rem] border-collapse text-sm">
        <caption className="sr-only">Customers by name, with limit, balance and age bands</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            <th scope="col" className={th}>
              Customer
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Limit
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Balance (as of)
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Used
            </th>
            {BANDS.map((b) => (
              <th key={b.key} scope="col" className={clsx(th, "text-right")}>
                {b.label}
              </th>
            ))}
            <th scope="col" className={th}>
              Status
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((r) => {
            const over = overBy(r.credit);
            return (
              <tr key={r.customer_id} className="align-top hover:bg-brand-50/40">
                <td className="px-3 py-2.5">
                  <Link
                    to="/customers/$customerId"
                    params={{ customerId: r.customer_id }}
                    search={{ tab: "credit" }}
                    className="font-semibold"
                  >
                    {r.name}
                  </Link>
                  <span className="block text-xs text-ink-subtle">
                    {r.code} · {r.home_branch_name ?? "All branches"}
                  </span>
                </td>
                <td className="px-3 py-2.5 text-right tabular-nums">
                  {r.credit.credit_limit ? plain(r.credit.credit_limit) : "Cash only"}
                </td>
                <td className="px-3 py-2.5 text-right tabular-nums">
                  {r.credit.balance ? plain(r.credit.balance) : "—"}
                  {r.credit.balance_as_of && (
                    <span className="block text-xs text-ink-subtle">
                      {formatDate(r.credit.balance_as_of)}
                    </span>
                  )}
                </td>
                <td className="px-3 py-2.5 text-right tabular-nums">
                  {r.credit.credit_limit ? (
                    <>
                      {r.credit.used_percent ? `${r.credit.used_percent}%` : plain(r.credit.used)}
                      <UsedBar credit={r.credit} />
                    </>
                  ) : (
                    "—"
                  )}
                </td>
                {BANDS.map((b) => {
                  const v = r.credit.ageing?.[b.key];
                  return (
                    <td
                      key={b.key}
                      className={clsx(
                        "px-3 py-2.5 text-right tabular-nums",
                        b.key !== "not_due" && v && v !== "0.00" && "font-semibold text-warning",
                      )}
                    >
                      {!v || v === "0.00" ? "—" : plain(v)}
                    </td>
                  );
                })}
                <td className="px-3 py-2.5">
                  <CustomerStatusPill status={r.status} />
                  {over && (
                    <span className="mt-0.5 block text-xs font-semibold text-danger">
                      Over by {kes(over)}
                    </span>
                  )}
                  {r.credit.pending_limit_request && (
                    <span className="mt-0.5 block text-xs text-ink-subtle">
                      Limit request {r.credit.pending_limit_request.code} pending
                    </span>
                  )}
                  {r.status !== "active" && r.status_reason && (
                    <span className="mt-0.5 block max-w-48 truncate text-xs text-ink-subtle">
                      {r.status_reason}
                    </span>
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
