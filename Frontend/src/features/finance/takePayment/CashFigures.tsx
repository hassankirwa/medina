//! A delivery run's cash figures, shared by the run page and finance's day list.

import clsx from "clsx";
import type { Schemas } from "../../../api/client";
import { amount } from "../finance";

/** Expected, collected and the difference of a run; a shortage stands out. */
export function CashFigures({ cash }: { cash: Schemas["RunCashDto"] }) {
  return (
    <dl className="grid grid-cols-2 gap-2 text-sm sm:grid-cols-4">
      <div>
        <dt className="text-ink-subtle">To collect</dt>
        <dd className="font-semibold">KES {amount(cash.expected)}</dd>
      </div>
      <div>
        <dt className="text-ink-subtle">Cash collected</dt>
        <dd className="font-semibold">KES {amount(cash.collected_cash)}</dd>
      </div>
      <div>
        <dt className="text-ink-subtle">M-Pesa collected</dt>
        <dd className="font-semibold">KES {amount(cash.collected_mpesa)}</dd>
      </div>
      <div>
        <dt className="text-ink-subtle">Difference</dt>
        <dd
          data-testid="cash-difference"
          className={clsx(
            "font-bold",
            cash.short && "rounded-control bg-danger-50 px-2 text-danger",
          )}
        >
          KES {amount(cash.difference)}
          {cash.short && " short"}
        </dd>
      </div>
    </dl>
  );
}
