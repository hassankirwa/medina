//! Warehouse → Product gaps (warehouse plan Phase 3): approved SKUs missing a GTIN, a case
//! size or the pharmacist's flags, so they can be filled in before scanning goes live.

import { Link } from "@tanstack/react-router";
import { ErrorNotice } from "../../components/ErrorNotice";
import { SelectField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useCurrentMe } from "../me/MeContext";
import { Td, Th } from "../products/panels";
import { WarehouseShell } from "./shells";
import { GAP_LABELS, handlingAccess, useProductGaps } from "./scanApi";

export function ProductGapsPage({
  missing,
  onMissing,
}: {
  missing: string | null;
  onMissing: (m: string | null) => void;
}) {
  const access = handlingAccess(useCurrentMe());
  return (
    <WarehouseShell tab="gaps" crumbs={[{ label: "Product gaps" }]} allow={access.read}>
      <Report missing={missing} onMissing={onMissing} />
    </WarehouseShell>
  );
}

function Report({
  missing,
  onMissing,
}: {
  missing: string | null;
  onMissing: (m: string | null) => void;
}) {
  const gaps = useProductGaps(missing);
  const r = gaps.data;
  return (
    <div className="flex flex-col gap-4">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-2xl font-bold">Product gaps</h1>
          <p className="text-sm text-ink-muted">
            What each approved product still needs before its packs can be scanned and put away.
          </p>
        </div>
        <SelectField
          label="Missing"
          value={missing ?? ""}
          onChange={(v) => onMissing(v || null)}
          options={[
            { value: "", label: "Anything" },
            ...Object.entries(GAP_LABELS).map(([value, label]) => ({ value, label })),
          ]}
          className="min-w-56"
        />
      </header>
      {gaps.isPending && <Spinner className="size-6" />}
      {gaps.error && <ErrorNotice error={gaps.error} />}
      {r && (
        <>
          <p className="text-sm" data-testid="gap-summary">
            {r.complete} of {r.skus} approved SKUs have everything.
          </p>
          {r.rows.length === 0 ? (
            <p className="glass p-4">Nothing is missing.</p>
          ) : (
            <div className="glass overflow-x-auto">
              <table className="w-full text-sm">
                <thead>
                  <tr>
                    <Th>Product</Th>
                    <Th>SKU</Th>
                    <Th>Missing</Th>
                  </tr>
                </thead>
                <tbody>
                  {r.rows.map((row) => (
                    <tr key={row.sku_id}>
                      <Td>
                        <Link
                          to="/products/p/$productId"
                          params={{ productId: row.product_id }}
                          className="font-semibold text-brand-700 underline"
                        >
                          {row.product_name}
                        </Link>
                      </Td>
                      <Td>
                        {row.sku_label} <span className="text-ink-muted">#{row.stock_code}</span>
                      </Td>
                      <Td>
                        <ul className="flex flex-wrap gap-1.5">
                          {row.missing.map((m) => (
                            <li key={m} className="chip bg-warning-50 px-2 py-0.5 text-xs">
                              {GAP_LABELS[m] ?? m}
                            </li>
                          ))}
                        </ul>
                      </Td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </>
      )}
    </div>
  );
}
