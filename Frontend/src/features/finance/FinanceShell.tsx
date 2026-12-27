//! Finance module frame (designs F0, J1, J2): the app shell with the module's section tabs and
//! the permission check every screen shares. Finance, the director and the auditor read; only
//! finance posts and reverses. A branch counter (`finance.counter`) reaches only the counter
//! screens (design F5c), so those pass `counter`; a sales supervisor (`finance.credit_note.raise`)
//! reaches only the credit note screens (design F4), so those pass `credit`; a collector
//! (`finance.collections`: telesales, supervisors) reaches only the collections worklist (F11),
//! which passes `collect`. Tabs appear as their screens are built (plan `finance`).

import { LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { effectivePermissions } from "../me/access";
import { useCurrentMe } from "../me/MeContext";
import { NoAccess } from "../products/ProductsShell";
import { financeAccess } from "./finance";
import { creditAccess } from "./invoices/invoices";
import { confirmBranches } from "./paymentChecker/api";
import { paymentAccess } from "./receipts/payments";
import { refundAccess } from "./refunds/api";

export type FinanceTab =
  | "overview"
  | "invoices"
  | "journals"
  | "payments"
  | "waiting"
  | "refunds"
  | "day"
  | "closeday"
  | "reconciliation"
  | "statements"
  | "credit"
  | "bills"
  | "close"
  | "settings";

export function FinanceShell({
  crumbs,
  tab,
  counter = false,
  credit = false,
  collect = false,
  waiting = false,
  refunds = false,
  children,
}: {
  crumbs?: Crumb[];
  tab?: FinanceTab;
  /** A counter screen: open to whoever takes payments at a branch. */
  counter?: boolean;
  /** A credit note screen: open to whoever raises credit notes at a branch. */
  credit?: boolean;
  /** The collections worklist: open to whoever collects (finance.collections). */
  collect?: boolean;
  /** Payments waiting: open to whoever matches a customer's code at a branch. */
  waiting?: boolean;
  /** Refunds: open to whoever asks for, approves or hands over one at a branch. */
  refunds?: boolean;
  children: ReactNode;
}) {
  const me = useCurrentMe();
  const access = financeAccess(me);
  const atCounter = counter && paymentAccess(me).counterBranches.length > 0;
  const raiser = creditAccess(me).raiseBranches.length > 0;
  const atCredit = credit && raiser;
  const collector = effectivePermissions(me).has("finance.collections");
  const atCollect = collect && collector;
  const matcher = confirmBranches(me).length > 0;
  const atWaiting = waiting && matcher;
  const refunder = refundAccess(me).read;
  const atRefunds = refunds && refunder;
  const open = access.read || atCounter || atCredit || atCollect || atWaiting || atRefunds;
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    {
      label: "Finance",
      to: access.read
        ? "/finance"
        : atCredit
          ? "/finance/credit-notes"
          : atCollect
            ? "/finance/collections"
            : atWaiting
              ? "/finance/payments/waiting"
              : atRefunds
                ? "/finance/refunds"
                : "/finance/counter",
    },
  ];
  const subnav = open ? (
    <ModuleNav>
      <nav aria-label="Finance sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          {access.read ? (
            <>
              <ModuleTab to="/finance" active={tab === "overview"}>
                Overview
              </ModuleTab>
              <ModuleTab to="/finance/invoices" active={tab === "invoices"}>
                Invoices
              </ModuleTab>
              <ModuleTab to="/finance/payments" active={tab === "payments"}>
                Payments
              </ModuleTab>
              <ModuleTab to="/finance/payments/waiting" active={tab === "waiting"}>
                Payments waiting
              </ModuleTab>
              <ModuleTab to="/finance/refunds" active={tab === "refunds"}>
                Refunds
              </ModuleTab>
              <ModuleTab to="/finance/day" active={tab === "day"}>
                Today&apos;s checks
              </ModuleTab>
              <ModuleTab to="/finance/reconciliation" active={tab === "reconciliation"}>
                Daily reconciliation
              </ModuleTab>
              <ModuleTab to="/finance/close-day" active={tab === "closeday"}>
                Close the day
              </ModuleTab>
              <ModuleTab to="/finance/statements" active={tab === "statements"}>
                Statements
              </ModuleTab>
              <ModuleTab to="/finance/ageing" active={tab === "credit"}>
                Credit control
              </ModuleTab>
              <ModuleTab to="/finance/journals" active={tab === "journals"}>
                Journals
              </ModuleTab>
              <ModuleTab to="/finance/bills" active={tab === "bills"}>
                Bills
              </ModuleTab>
              <ModuleTab to="/finance/close" active={tab === "close"}>
                Month end
              </ModuleTab>
              <ModuleTab to="/finance/settings/accounts" active={tab === "settings"}>
                Settings
              </ModuleTab>
            </>
          ) : (
            <>
              {paymentAccess(me).counterBranches.length > 0 && (
                <ModuleTab to="/finance/counter" active={tab === "payments"}>
                  Counter receipt
                </ModuleTab>
              )}
              {matcher && (
                <ModuleTab to="/finance/payments/waiting" active={tab === "waiting"}>
                  Payments waiting
                </ModuleTab>
              )}
              {refunder && (
                <ModuleTab to="/finance/refunds" active={tab === "refunds"}>
                  Refunds
                </ModuleTab>
              )}
              {paymentAccess(me).counterBranches.length > 0 && (
                <ModuleTab to="/finance/day" active={tab === "day"}>
                  Today&apos;s checks
                </ModuleTab>
              )}
              {paymentAccess(me).counterBranches.length > 0 && (
                <ModuleTab to="/finance/close-day" active={tab === "closeday"}>
                  Close the day
                </ModuleTab>
              )}
              {raiser && (
                <ModuleTab to="/finance/credit-notes" active={tab === "invoices"}>
                  Credit notes
                </ModuleTab>
              )}
              {collector && (
                <ModuleTab to="/finance/collections" active={tab === "credit"}>
                  Collections
                </ModuleTab>
              )}
            </>
          )}
        </ul>
      </nav>
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {open ? children : <NoAccess what="Finance" />}
    </AppShell>
  );
}
