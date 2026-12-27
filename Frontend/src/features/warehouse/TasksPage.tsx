//! Warehouse → Tasks (warehouse plan Phase 5, 11.5): open refill tasks for the pick bins,
//! raised by Medina when a bin falls below its minimum. A switch shows the last done and
//! cancelled ones too.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { CheckboxField, SelectField } from "../../components/Form";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import {
  PUT_AWAY_ERROR,
  TASK_STATUS,
  TASK_TONE,
  putAwayAccess,
  useWarehouseTasks,
  type WarehouseTask,
} from "./putAwayApi";
import { WarehouseShell } from "./shells";

export function TasksPage() {
  const access = putAwayAccess(useCurrentMe());
  const [site, setSite] = useState(access.sites[0]?.id ?? "");
  const [all, setAll] = useState(false);
  const tasks = useWarehouseTasks(site, all);
  return (
    <WarehouseShell tab="tasks" crumbs={[{ label: "Tasks" }]} allow={access.sites.length > 0}>
      <div className="flex flex-col gap-5">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold">Tasks</h1>
            <p className="text-sm text-ink-muted">
              Refills for pick bins that are running low. Earliest-expiring stock goes first.
            </p>
          </div>
          {access.sites.length > 1 && (
            <SelectField
              label="Site"
              value={site}
              onChange={setSite}
              options={access.sites.map((s) => ({ value: s.id, label: s.name }))}
              className="min-w-56"
            />
          )}
        </header>
        <CheckboxField label="Show done and cancelled tasks too" checked={all} onChange={setAll} />
        {tasks.isPending && <Loading />}
        {tasks.error && <ErrorNotice error={tasks.error} friendly={PUT_AWAY_ERROR} />}
        {tasks.data && tasks.data.length === 0 && (
          <p className="glass p-5 text-ink-muted">No open tasks. Every pick bin is stocked.</p>
        )}
        {tasks.data && tasks.data.length > 0 && (
          <ul aria-label="Tasks" className="flex flex-col gap-2">
            {tasks.data.map((t) => (
              <TaskRow key={t.id} t={t} />
            ))}
          </ul>
        )}
      </div>
    </WarehouseShell>
  );
}

function TaskRow({ t }: { t: WarehouseTask }) {
  return (
    <li className="glass">
      <Link
        to="/warehouse/tasks/$taskId"
        params={{ taskId: t.id }}
        className="flex min-h-16 flex-wrap items-center justify-between gap-3 p-4 hover:bg-brand-50"
      >
        <span className="min-w-0">
          <span className="block font-semibold">
            Refill {t.to_code}: {t.product_name}
          </span>
          <span className="block text-sm text-ink-muted">
            {t.moved_quantity ?? t.quantity} {t.base_unit} · raised by{" "}
            {t.created_by_name ?? "Medina"}
          </span>
        </span>
        <span className={clsx("chip px-2.5 py-0.5 text-xs", TASK_TONE[t.status])}>
          {TASK_STATUS[t.status] ?? t.status}
        </span>
      </Link>
    </li>
  );
}
