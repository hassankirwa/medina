//! Customers → Price agreements (design S5a; plan `sales-customers` phase 3, BD-52): every
//! agreement the user may read, newest first, with its customer, selling site, number of
//! prices, period and status. Filters (search, status, site, ending in 30 days) live in the
//! URL. The search matches the customer or the agreement number on the loaded list.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Handshake, Plus, Search } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { inputClass } from "../../components/Form";
import { useCurrentMe } from "../me/MeContext";
import { Loading, NoAccess } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { CustomersShell } from "./CustomersShell";
import {
  AGREEMENT_ERROR,
  AGREEMENT_STATUS_TONE,
  AGREEMENT_STATUSES,
  AGREEMENT_STATUS_LABEL,
  agreementAccess,
  agreementStatusText,
  type AgreementStatus,
  type AgreementSummary,
} from "./agreements";
import { useAgreements } from "./agreementsApi";

export interface AgreementsSearch {
  q?: string;
  status?: AgreementStatus;
  branch?: string;
  ending?: boolean;
}

const select =
  "min-h-11 min-w-0 flex-1 basis-36 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

export function AgreementsPage(search: AgreementsSearch) {
  const me = useCurrentMe();
  const access = agreementAccess(me);
  const navigate = useNavigate();
  const list = useAgreements(
    {
      status: search.status,
      branch_id: search.branch,
      ending_within_days: search.ending ? 30 : undefined,
    },
    access.read,
  );
  const go = (next: AgreementsSearch) =>
    void navigate({ to: "/customers/agreements", search: { ...search, ...next }, replace: true });
  const branches = me.branches.filter((b) => b.branch.active).map((b) => b.branch);
  const q = (search.q ?? "").trim().toLowerCase();
  const items = (list.data?.items ?? []).filter(
    (a) =>
      !q ||
      a.number.toLowerCase().includes(q) ||
      a.customer_name.toLowerCase().includes(q) ||
      a.customer_code.toLowerCase().includes(q),
  );
  const filtered = !!(search.q || search.status || search.branch || search.ending);

  return (
    <CustomersShell tab="agreements" crumbs={[{ label: "Price agreements" }]}>
      {!access.read ? (
        <NoAccess what="price agreements" />
      ) : (
        <div className="mx-auto flex max-w-6xl flex-col gap-5">
          <header className="flex flex-wrap items-end justify-between gap-3">
            <div className="min-w-0">
              <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
                Price agreements
              </h1>
              <p className="mt-1 max-w-3xl text-ink-subtle">
                Prices agreed with one customer at one selling site for a period. They apply
                whatever the customer&apos;s price level, and change only through an approved
                request.
              </p>
            </div>
            {access.manage && (
              <Link to="/customers/agreements/new" className="btn btn-primary">
                <Plus aria-hidden className="size-5" /> New agreement
              </Link>
            )}
          </header>

          <form
            role="search"
            aria-label="Agreement filters"
            className="flex flex-wrap items-center gap-2.5"
            onSubmit={(e) => e.preventDefault()}
          >
            <label className="relative min-w-0 flex-[1_1_16rem]">
              <span className="sr-only">Customer or agreement number</span>
              <Search
                aria-hidden
                className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
              />
              <input
                type="search"
                className={`${inputClass} pl-9`}
                placeholder="Customer or agreement no."
                value={search.q ?? ""}
                onChange={(e) => go({ q: e.target.value || undefined })}
              />
            </label>
            <select
              aria-label="Status"
              className={select}
              value={search.status ?? ""}
              onChange={(e) =>
                go({ status: (e.target.value || undefined) as AgreementStatus | undefined })
              }
            >
              <option value="">All statuses</option>
              {AGREEMENT_STATUSES.map((s) => (
                <option key={s} value={s}>
                  {AGREEMENT_STATUS_LABEL[s]}
                </option>
              ))}
            </select>
            {branches.length > 1 && (
              <select
                aria-label="Selling site"
                className={select}
                value={search.branch ?? ""}
                onChange={(e) => go({ branch: e.target.value || undefined })}
              >
                <option value="">All sites</option>
                {branches.map((b) => (
                  <option key={b.id} value={b.id}>
                    {b.name}
                  </option>
                ))}
              </select>
            )}
            <label className="flex min-h-11 items-center gap-2 font-semibold">
              <input
                type="checkbox"
                className="size-4 accent-brand-600"
                checked={!!search.ending}
                onChange={(e) => go({ ending: e.target.checked || undefined })}
              />
              Ending in 30 days
            </label>
          </form>

          <section aria-labelledby="agreements-heading" className="glass px-5 py-5 sm:px-7">
            <h2 id="agreements-heading" className="flex items-center gap-2 text-xl font-bold">
              <Handshake aria-hidden className="size-5 text-brand-600" /> Agreements
            </h2>
            {list.isPending ? (
              <Loading />
            ) : list.error ? (
              <ErrorNotice error={list.error} className="mt-3" friendly={AGREEMENT_ERROR} />
            ) : items.length === 0 ? (
              <div className="mt-3 space-y-2">
                <p>{filtered ? "No agreements match these filters." : "No agreements yet."}</p>
                {filtered && (
                  <button
                    type="button"
                    className="btn btn-outline"
                    onClick={() =>
                      go({ q: undefined, status: undefined, branch: undefined, ending: undefined })
                    }
                  >
                    Clear filters
                  </button>
                )}
              </div>
            ) : (
              <AgreementTable items={items} />
            )}
          </section>
        </div>
      )}
    </CustomersShell>
  );
}

export function AgreementStatusPill({ agreement }: { agreement: AgreementSummary }) {
  return (
    <span
      className={clsx(
        "chip px-2.5 py-0.5 text-xs",
        agreement.open_amendment
          ? "bg-warning-50 text-warning"
          : AGREEMENT_STATUS_TONE[agreement.status],
      )}
    >
      {agreementStatusText(agreement)}
    </span>
  );
}

function AgreementTable({ items }: { items: AgreementSummary[] }) {
  const th = "px-3 py-2";
  return (
    <div className="mt-4 overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[44rem] border-collapse text-sm">
        <caption className="sr-only">Price agreements, newest first</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            <th scope="col" className={th}>
              Agreement
            </th>
            <th scope="col" className={th}>
              Customer
            </th>
            <th scope="col" className={th}>
              Site
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Prices
            </th>
            <th scope="col" className={th}>
              Effective
            </th>
            <th scope="col" className={th}>
              Status
            </th>
            <th scope="col" className={th}>
              Updated
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((a) => (
            <tr key={a.id} className="align-top hover:bg-brand-50/40">
              <td className="px-3 py-2.5">
                <Link
                  to="/customers/agreements/$agreementId"
                  params={{ agreementId: a.id }}
                  className="font-semibold"
                >
                  {a.number}
                </Link>
              </td>
              <td className="px-3 py-2.5">
                <Link
                  to="/customers/$customerId"
                  params={{ customerId: a.customer_id }}
                  search={{ tab: "pricing" }}
                  className="font-semibold text-ink hover:text-brand-700"
                >
                  {a.customer_name}
                </Link>
                <span className="block text-xs text-ink-subtle">{a.customer_code}</span>
              </td>
              <td className="px-3 py-2.5">{a.branch.name}</td>
              <td className="px-3 py-2.5 text-right tabular-nums">{a.line_count}</td>
              <td className="px-3 py-2.5 whitespace-nowrap">
                {formatDate(a.valid_from)} – {formatDate(a.valid_to)}
              </td>
              <td className="px-3 py-2.5">
                <AgreementStatusPill agreement={a} />
              </td>
              <td className="px-3 py-2.5 whitespace-nowrap text-ink-subtle">
                {formatDate(a.updated_at.slice(0, 10))}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
