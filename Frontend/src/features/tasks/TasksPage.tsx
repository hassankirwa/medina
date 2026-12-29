//! My Tasks (sales designs X1, X1p; plan `sales-customers` phase 4): everything waiting for the
//! signed-in person's decision across modules, oldest first, and what they decided in the last
//! 90 days, plus warehouse and receiving work to do. Rows open the existing pages. A document the person made is listed with
//! the approve disabled: someone else must decide it. View, type and branch live in the URL.
//! A table from tablet up; cards on a phone.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ChevronRight, ClipboardCheck, LayoutGrid } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { AppShell } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { useMyTasks } from "./api";
import {
  age,
  branchChoices,
  DECISION_LABEL,
  DECISION_TONE,
  documentDetail,
  documentLabel,
  stakeText,
  stakeWarns,
  TASK_TYPE_LABEL,
  TASK_TYPES,
  taskLink,
  type Task,
  type TaskType,
  type TaskView,
} from "./labels";

export interface TasksSearch {
  view?: TaskView;
  type?: TaskType;
  branch?: string;
}

const select =
  "min-h-11 min-w-0 flex-1 basis-36 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 sm:flex-none";

const SELF_NOTE = "You created this. Another approver must decide.";

export function TasksPage(search: TasksSearch) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const view = search.view ?? "waiting";
  const list = useMyTasks({ view, type: search.type, branch_id: search.branch });
  const all = useMyTasks({ view });
  const go = (next: TasksSearch) =>
    void navigate({ to: "/tasks", search: { ...search, ...next }, replace: true });
  const items = list.data?.items ?? [];
  const branches = branchChoices(
    all.data?.items ?? [],
    me.branches.map((b) => ({ id: b.branch.id, name: b.branch.name })),
  );
  const filtered = !!(search.type || search.branch);
  const waiting = view === "waiting";
  const total = list.data?.total ?? 0;

  return (
    <AppShell
      crumbs={[{ label: "Workspace", to: "/workspace" }, { label: "My Tasks" }]}
      subnav={
        <ModuleNav>
          <nav aria-label="My Tasks views" className="min-w-0 shrink-0">
            <ul className="flex items-stretch">
              <ModuleTab to="/workspace">
                <LayoutGrid aria-hidden className="size-4" /> All modules
              </ModuleTab>
              <ViewTab view="waiting" current={view} search={search}>
                Waiting for me
              </ViewTab>
              <ViewTab view="done" current={view} search={search}>
                Done by me
              </ViewTab>
            </ul>
          </nav>
        </ModuleNav>
      }
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            My Tasks
            {waiting && list.data && !filtered && (
              <span className="ml-2 align-middle text-lg font-bold text-ink-subtle">· {total}</span>
            )}
          </h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            {waiting
              ? "Everything waiting for you, oldest first: approvals to decide and work to do. Open a task to deal with it on its own page."
              : "What you approved, rejected, released or held in the last 90 days, newest first."}
          </p>
        </header>

        <form
          role="search"
          aria-label="Task filters"
          className="flex flex-wrap items-center gap-2.5"
          onSubmit={(e) => e.preventDefault()}
        >
          <select
            aria-label="Type"
            className={select}
            value={search.type ?? ""}
            onChange={(e) => go({ type: (e.target.value || undefined) as TaskType | undefined })}
          >
            <option value="">All types</option>
            {TASK_TYPES.map((t) => (
              <option key={t} value={t}>
                {TASK_TYPE_LABEL[t]}
              </option>
            ))}
          </select>
          {(branches.length > 1 || search.branch) && (
            <select
              aria-label="Branch"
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
          <span className="text-sm font-semibold text-ink-subtle">
            {waiting ? "Oldest first" : "Newest first"}
          </span>
        </form>

        <section aria-labelledby="tasks-heading" className="glass px-4 py-5 sm:px-7">
          <h2 id="tasks-heading" className="flex items-center gap-2 text-xl font-bold">
            <ClipboardCheck aria-hidden className="size-5 text-brand-600" />
            {waiting ? "Waiting for me" : "Done by me"}
          </h2>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} className="mt-3" />
          ) : items.length === 0 ? (
            <div className="mt-3 space-y-2">
              <p>
                {filtered
                  ? "No tasks match these filters."
                  : waiting
                    ? "Nothing is waiting for you."
                    : "You have decided nothing in the last 90 days."}
              </p>
              {filtered && (
                <button
                  type="button"
                  className="btn btn-outline"
                  onClick={() => go({ type: undefined, branch: undefined })}
                >
                  Clear filters
                </button>
              )}
            </div>
          ) : (
            <>
              <TaskTable items={items} done={!waiting} />
              <TaskCards items={items} done={!waiting} />
              {total > items.length && (
                <p className="mt-3 text-sm text-ink-subtle">
                  Showing the first {items.length} of {total}. Filter by type or branch to see the
                  rest.
                </p>
              )}
            </>
          )}
        </section>
      </div>
    </AppShell>
  );
}

function ViewTab({
  view,
  current,
  search,
  children,
}: {
  view: TaskView;
  current: TaskView;
  search: TasksSearch;
  children: string;
}) {
  const active = view === current;
  return (
    <li className="flex shrink-0">
      <Link
        to="/tasks"
        search={{ ...search, view: view === "waiting" ? undefined : view }}
        aria-current={active ? "page" : undefined}
        className={clsx(
          "inline-flex min-h-11 shrink-0 items-center gap-2 border-b-2 px-3 font-semibold whitespace-nowrap transition",
          active
            ? "border-brand-600 text-brand-700"
            : "border-transparent text-ink-muted hover:border-line hover:text-brand-700",
        )}
      >
        {children}
      </Link>
    </li>
  );
}

function Decision({ task }: { task: Task }) {
  if (!task.decision) return null;
  return (
    <span className={clsx("chip px-2.5 py-0.5 text-xs", DECISION_TONE[task.decision])}>
      {DECISION_LABEL[task.decision]}
    </span>
  );
}

function Stake({ task }: { task: Task }) {
  return (
    <span className={clsx(stakeWarns(task) && "font-semibold text-warning")}>
      {stakeText(task)}
    </span>
  );
}

function Requester({ task }: { task: Task }) {
  return (
    <>
      {task.requested_by ?? "—"}
      {task.self_created && <span className="text-ink-subtle"> (you)</span>}
    </>
  );
}

function OpenAction({ task, label }: { task: Task; label: string }) {
  if (task.self_created)
    return (
      <span className="flex flex-col items-end gap-1">
        <span className="flex items-center gap-2">
          <Link {...taskLink(task)} className="btn btn-outline min-h-9 px-3 text-sm">
            Open
          </Link>
          <button
            type="button"
            disabled
            aria-describedby={`self-${task.key}`}
            className="btn btn-primary min-h-9 px-3 text-sm"
          >
            Approve
          </button>
        </span>
        <span id={`self-${task.key}`} className="max-w-56 text-right text-xs text-ink-subtle">
          {SELF_NOTE}
        </span>
      </span>
    );
  return (
    <Link
      {...taskLink(task)}
      aria-label={`${label} ${documentLabel(task)}`}
      className="btn btn-outline min-h-9 px-3 text-sm"
    >
      {label}
    </Link>
  );
}

function TaskTable({ items, done }: { items: Task[]; done: boolean }) {
  const th = "px-3 py-2";
  return (
    <div className="relative mt-4 hidden overflow-x-auto rounded-control border border-line sm:block">
      <table className="w-full min-w-[44rem] border-collapse text-sm">
        <caption className="sr-only">
          {done ? "Decisions, newest first" : "Tasks waiting for you, oldest first"}
        </caption>
        <thead className="bg-surface text-left text-xs font-bold tracking-wide text-ink-subtle uppercase">
          <tr>
            <th scope="col" className={th}>
              Type
            </th>
            <th scope="col" className={th}>
              Document
            </th>
            <th scope="col" className={th}>
              Requested by
            </th>
            <th scope="col" className={th}>
              Branch
            </th>
            <th scope="col" className={th}>
              {done ? "Decided" : "Age"}
            </th>
            <th scope="col" className={th}>
              What&apos;s at stake
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              <span className="sr-only">Action</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {items.map((t) => {
            const detail = documentDetail(t);
            return (
              <tr
                key={t.key}
                data-testid="task-row"
                className={clsx(
                  "border-t border-line align-top",
                  t.self_created && "bg-surface/60",
                )}
              >
                <td className="px-3 py-3 font-semibold">{TASK_TYPE_LABEL[t.type]}</td>
                <td className="px-3 py-3">
                  <span className="font-semibold">{documentLabel(t)}</span>
                  {detail && <span className="block text-xs text-ink-subtle">{detail}</span>}
                </td>
                <td className="px-3 py-3">
                  <Requester task={t} />
                </td>
                <td className="px-3 py-3">{t.branch?.name ?? "Organization"}</td>
                <td className="px-3 py-3 whitespace-nowrap">
                  {done && t.decided_at ? (
                    <span className="flex flex-col items-start gap-1">
                      <Decision task={t} />
                      <span className="text-xs text-ink-subtle">{age(t.decided_at)} ago</span>
                    </span>
                  ) : (
                    age(t.requested_at)
                  )}
                </td>
                <td className="px-3 py-3">
                  <Stake task={t} />
                </td>
                <td className="px-3 py-3 text-right">
                  <OpenAction task={t} label="Open" />
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function TaskCards({ items, done }: { items: Task[]; done: boolean }) {
  return (
    <ul className="mt-4 flex flex-col gap-3 sm:hidden" aria-label="Tasks">
      {items.map((t) => (
        <li
          key={t.key}
          data-testid="task-card"
          className="rounded-control border border-line bg-white px-4 py-3"
        >
          <p className="flex items-center justify-between gap-2 text-sm">
            <span className="font-bold text-brand-700">{TASK_TYPE_LABEL[t.type]}</span>
            <span className="text-ink-subtle">
              {done && t.decided_at ? <Decision task={t} /> : age(t.requested_at)}
            </span>
          </p>
          {t.self_created ? (
            <p className="mt-1 font-semibold">{documentLabel(t)}</p>
          ) : (
            <Link
              {...taskLink(t)}
              className="mt-1 flex items-center justify-between gap-2 font-semibold text-ink hover:text-brand-700"
            >
              {documentLabel(t)}
              <ChevronRight aria-hidden className="size-4 shrink-0 text-ink-subtle" />
            </Link>
          )}
          <p className="text-sm text-ink-subtle">
            <Requester task={t} /> · {t.branch?.name ?? "Organization"}
          </p>
          <p className="mt-1 text-sm">
            <Stake task={t} />
          </p>
          {t.self_created && (
            <div className="mt-2 flex flex-wrap items-center gap-2">
              <Link {...taskLink(t)} className="btn btn-outline min-h-9 px-3 text-sm">
                Open
              </Link>
              <button type="button" disabled className="btn btn-primary min-h-9 px-3 text-sm">
                Approve
              </button>
              <span className="text-xs text-ink-subtle">{SELF_NOTE}</span>
            </div>
          )}
        </li>
      ))}
    </ul>
  );
}
