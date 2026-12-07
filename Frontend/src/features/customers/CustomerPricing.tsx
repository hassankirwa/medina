//! A customer's Pricing tab (design S2d; plan `sales-customers` phase 3, BD-52): the price
//! level, the customer's agreements with their agreed prices beside the branch list price,
//! and "What this customer pays": a product at a selling site gives each sale unit's price
//! and where it comes from (agreement, branch list or organization list).

import { Link } from "@tanstack/react-router";
import { Plus } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { SelectField } from "../../components/Form";
import { useCurrentMe } from "../me/MeContext";
import { SkuSearch, type PickedSku } from "../procurement/SkuPicker";
import { usePriceList } from "../products/pricingApi";
import { formatMoney } from "../products/pricingMath";
import { Loading, PhasePlaceholder } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import type { Customer } from "./api";
import { AgreementStatusPill } from "./AgreementsPage";
import { AGREEMENT_ERROR, agreementAccess, sourceText, type AgreementSummary } from "./agreements";
import { useAgreement, useAgreements, useCustomerPrices } from "./agreementsApi";
import { LEVEL_LABEL } from "./labels";

export function CustomerPricing({ customer: c }: { customer: Customer }) {
  const access = agreementAccess(useCurrentMe());
  if (!access.read) {
    return (
      <PhasePlaceholder
        title="Pricing"
        note={`Price level ${LEVEL_LABEL[c.price_level]}. Prices show to those who quote or set them.`}
      />
    );
  }
  return (
    <div className="grid items-start gap-5 lg:grid-cols-2">
      <Agreements customer={c} manage={access.manage} />
      <WhatTheyPay customer={c} />
    </div>
  );
}

function Agreements({ customer: c, manage }: { customer: Customer; manage: boolean }) {
  const list = useAgreements({ customer_id: c.id });
  const items = (list.data?.items ?? []).filter((a) => a.status !== "expired");
  return (
    <section
      aria-labelledby="agreements-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-6"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="agreements-heading" className="text-lg font-bold">
          Price level &amp; agreements
        </h2>
        {manage && (
          <Link
            to="/customers/agreements/new"
            search={{ customer: c.id }}
            className="btn btn-outline"
          >
            <Plus aria-hidden className="size-5" /> New agreement
          </Link>
        )}
      </div>
      <p>
        Price level <span className="font-semibold">{LEVEL_LABEL[c.price_level]}</span>
      </p>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} friendly={AGREEMENT_ERROR} />
      ) : items.length === 0 ? (
        <p className="text-ink-subtle">No current agreement. The customer pays list prices.</p>
      ) : (
        items.map((a) => <AgreementBlock key={a.id} agreement={a} />)
      )}
    </section>
  );
}

function AgreementBlock({ agreement: a }: { agreement: AgreementSummary }) {
  const detail = useAgreement(a.id);
  const lines = detail.data?.lines ?? [];
  return (
    <div className="flex flex-col gap-2 border-t border-line pt-3">
      <p className="flex flex-wrap items-center gap-2">
        <span>
          Agreement{" "}
          <Link
            to="/customers/agreements/$agreementId"
            params={{ agreementId: a.id }}
            className="font-semibold"
          >
            {a.number}
          </Link>{" "}
          · {formatDate(a.valid_from)} – {formatDate(a.valid_to)} · {a.branch.name}
        </span>
        <AgreementStatusPill agreement={a} />
      </p>
      {detail.isPending ? (
        <Loading />
      ) : lines.length === 0 ? (
        <p className="text-sm text-ink-subtle">No prices in force yet.</p>
      ) : (
        <div className="overflow-x-auto rounded-control border border-line">
          <table className="w-full min-w-[28rem] border-collapse text-sm">
            <caption className="sr-only">Prices agreed in {a.number}</caption>
            <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
              <tr className="text-left">
                <th scope="col" className="px-3 py-2">
                  Product
                </th>
                <th scope="col" className="px-3 py-2">
                  Unit
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Agreed price
                </th>
                <th scope="col" className="px-3 py-2 text-right">
                  Branch list price
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {lines.map((l) => (
                <tr key={`${l.sku.sku_id}:${l.unit_code}`}>
                  <td className="px-3 py-2">{l.sku.sku_label}</td>
                  <td className="px-3 py-2">{l.unit_code}</td>
                  <td className="px-3 py-2 text-right font-bold tabular-nums">
                    KES {formatMoney(l.agreed_price)}
                  </td>
                  <td className="px-3 py-2 text-right tabular-nums">
                    {l.list_price ? `KES ${formatMoney(l.list_price)}` : "—"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

function WhatTheyPay({ customer: c }: { customer: Customer }) {
  const sites = usePriceList({ limit: 1 }).data?.sites ?? [];
  const [sku, setSku] = useState<PickedSku | null>(null);
  const [site, setSite] = useState<string | null>(null);
  const branchId =
    site ??
    sites.find((s) => s.branch_id === c.home_branch_id)?.branch_id ??
    sites[0]?.branch_id ??
    "";
  const prices = useCustomerPrices(c.id, sku?.id, branchId || null);
  return (
    <section aria-labelledby="pays-heading" className="glass flex flex-col gap-4 px-5 py-5 sm:px-6">
      <h2 id="pays-heading" className="text-lg font-bold">
        What this customer pays
      </h2>
      {sku ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p>
            Product <span className="font-semibold">{sku.label}</span>
          </p>
          <button type="button" className="btn btn-outline" onClick={() => setSku(null)}>
            Change product
          </button>
        </div>
      ) : (
        <SkuSearch onPick={setSku} />
      )}
      <SelectField
        label="Selling branch"
        value={branchId}
        onChange={setSite}
        options={sites.map((s) => ({ value: s.branch_id, label: s.name }))}
      />
      {sku && branchId && (
        <>
          {prices.isPending ? (
            <Loading />
          ) : prices.error ? (
            <ErrorNotice error={prices.error} friendly={AGREEMENT_ERROR} />
          ) : (
            <div className="overflow-x-auto rounded-control border border-line">
              <table className="w-full min-w-[22rem] border-collapse text-sm">
                <caption className="sr-only">
                  What {c.name} pays at {prices.data.branch.name}
                </caption>
                <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
                  <tr className="text-left">
                    <th scope="col" className="px-3 py-2">
                      Unit
                    </th>
                    <th scope="col" className="px-3 py-2 text-right">
                      Price
                    </th>
                    <th scope="col" className="px-3 py-2">
                      Source
                    </th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {prices.data.units.map((u) => (
                    <tr key={u.unit_code}>
                      <td className="px-3 py-2">{u.unit_name}</td>
                      <td className="px-3 py-2 text-right font-bold tabular-nums">
                        {u.price ? `KES ${formatMoney(u.price)}` : "—"}
                      </td>
                      <td className="px-3 py-2">{sourceText(u)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </>
      )}
      <p className="text-sm text-ink-subtle">
        The price is frozen on the order line at confirmation.
      </p>
    </section>
  );
}
