//! One balance hold, opened from My Tasks (plan `finance-revision` 4.4, 4.2.9): money from
//! another branch for a Balance approver here, or a customer with overdue invoices for the
//! head of branch. Confirm or refuse it, and open the order.

import { Link } from "@tanstack/react-router";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Loading } from "../../products/ProductsShell";
import { SalesShell } from "../../sales/SalesShell";
import { amount } from "../finance";
import { HOLD_ERROR, useHold } from "./api";
import { HoldRow } from "./BalancePanel";

export function HoldPage({ holdId }: { holdId: string }) {
  const hold = useHold(holdId);
  return (
    <SalesShell
      tab="orders"
      crumbs={[
        { label: "Sales orders", to: "/sales/orders" },
        { label: hold.data ? `Balance for ${hold.data.order_code}` : "Balance hold" },
      ]}
    >
      {hold.isPending ? (
        <Loading />
      ) : hold.error ? (
        <div className="glass mx-auto max-w-xl px-6 py-6">
          <ErrorNotice error={hold.error} friendly={HOLD_ERROR} />
        </div>
      ) : (
        <section className="glass mx-auto flex max-w-2xl flex-col gap-3 px-6 py-6">
          <h1 className="text-xl font-bold">
            {hold.data.customer_name}: KES {amount(hold.data.amount)} for {hold.data.order_code}
          </h1>
          <p className="text-sm">
            {hold.data.cross_branch &&
              `Received at ${hold.data.receiving_branch_name ?? "another branch"}, used at ${hold.data.selling_branch_name}. No money moves between accounts: the branch that received it is told.`}
            {hold.data.overdue &&
              " The customer has overdue invoices; the salesperson says why the money goes on this order instead."}
          </p>
          <ul>
            <HoldRow hold={hold.data} />
          </ul>
          <Link
            to="/sales/orders/$orderId"
            params={{ orderId: hold.data.order_id }}
            className="btn btn-outline self-start"
          >
            Open {hold.data.order_code}
          </Link>
        </section>
      )}
    </SalesShell>
  );
}
