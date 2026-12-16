//! Stock movements (/inventory/movements?branch=&kind=&sku=&from=&to=): every posting at a
//! site, newest first, grouped by day: what moved, why (kind and source document), how many
//! lines and who posted it. A row opens the posting with its lines; people who may post
//! adjustments there can reverse an adjustment from it. Full-width table, cards on a phone.

import * as Dialog from "@radix-ui/react-dialog";
import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ArrowLeftRight, Search, X } from "lucide-react";
import { useState, type ReactNode } from "react";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { StatusScreen } from "../../components/StatusScreen";
import { useCurrentMe } from "../me/MeContext";
import { searchable, useProductSearch, useRecord, type Sku } from "../products/api";
import { usePosting } from "../products/adjustApi";
import { formatDateTime, formatQty } from "../products/labels";
import { Loading, NoAccess } from "../products/ProductsShell";
import { ReverseForm } from "../products/RecentAdjustments";
import {
  BUCKET_LABEL,
  branchesWith,
  canAt,
  pickBranch,
  postingRef,
  signed,
} from "../products/stockAdjust";
import { formatDate, localToday } from "../products/stockLabels";
import { InventoryShell } from "./InventoryShell";
import {
  KIND_LABEL,
  KIND_TONE,
  POSTING_KINDS,
  dayLabel,
  sourceLink,
  type MovementsSearch,
} from "./inventory";

type PostingSummary = Schemas["PostingSummaryDto"];
type PostingPage = Schemas["PostingPage"];

const PAGE = 50;

function usePostings(branchId: string | null, s: MovementsSearch) {
  return useInfiniteQuery<PostingPage, ApiError>({
    queryKey: ["stock", "postings", branchId, "feed", s],
    initialPageParam: undefined as number | undefined,
    queryFn: ({ pageParam }) =>
      call(
        api.GET("/api/v1/branches/{branch_id}/stock/postings", {
          params: {
            path: { branch_id: branchId ?? "" },
            query: {
              kind: s.kind,
              sku_id: s.sku,
              from: s.from,
              to: s.to,
              limit: PAGE,
              before: pageParam as number | undefined,
            },
          },
        }),
      ),
    getNextPageParam: (last) => last.next_before ?? undefined,
    enabled: !!branchId,
    placeholderData: keepPreviousData,
  });
}

export function MovementsPage(search: MovementsSearch) {
  const me = useCurrentMe();
  const readable = branchesWith(me, "inventory.stock.read");
  if (readable.length === 0) {
    return (
      <InventoryShell tab="movements" crumbs={[{ label: "Movements" }]}>
        <NoAccess what="stock movements" />
      </InventoryShell>
    );
  }
  return (
    <InventoryShell tab="movements" crumbs={[{ label: "Movements" }]}>
      <Movements {...search} />
    </InventoryShell>
  );
}

function Movements(search: MovementsSearch) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const readable = branchesWith(me, "inventory.stock.read");
  const branchId = pickBranch(readable, search.branch);
  const branch = readable.find((b) => b.id === branchId);
  const go = (next: Partial<MovementsSearch>) =>
    void navigate({ to: "/inventory/movements", search: { ...search, ...next }, replace: true });
  const feed = usePostings(branchId, search);
  const [open, setOpen] = useState<PostingSummary | null>(null);
  const filtered = !!(search.kind || search.sku || search.from || search.to);

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-1">
        <h1 className="text-3xl font-extrabold tracking-tight">Stock movements</h1>
        <p>
          Every posting at {branch?.name ?? "the branch"}, newest first: goods in, goods out, status
          changes and corrections.
        </p>
      </div>

      <div className="glass flex flex-col gap-3 px-4 py-4 sm:px-5 xl:flex-row xl:flex-wrap xl:items-end">
        {readable.length > 1 && (
          <Select
            label="Branch"
            value={branchId ?? ""}
            onChange={(v) => go({ branch: v || undefined })}
            options={readable.map((b) => ({ value: b.id, label: b.name }))}
          />
        )}
        <Select
          label="Kind"
          value={search.kind ?? ""}
          onChange={(v) => go({ kind: POSTING_KINDS.find((k) => k === v) })}
          options={[
            { value: "", label: "Every kind" },
            ...POSTING_KINDS.map((k) => ({ value: k, label: KIND_LABEL[k] })),
          ]}
        />
        <DateInput
          label="From"
          value={search.from}
          max={search.to}
          onChange={(v) => go({ from: v })}
        />
        <DateInput label="To" value={search.to} min={search.from} onChange={(v) => go({ to: v })} />
        <SkuFilter branchId={branchId} sku={search.sku} onChange={(sku) => go({ sku })} />
        {filtered && (
          <button
            type="button"
            className="btn btn-ghost self-start xl:self-end"
            onClick={() => go({ kind: undefined, sku: undefined, from: undefined, to: undefined })}
          >
            Clear filters
          </button>
        )}
      </div>

      {feed.isPending ? (
        <Loading />
      ) : feed.error ? (
        <ErrorNotice error={feed.error} />
      ) : (
        <Feed
          items={feed.data.pages.flatMap((p) => p.items)}
          filtered={filtered}
          onOpen={setOpen}
          more={
            feed.hasNextPage ? (
              <button
                type="button"
                className="btn btn-outline"
                disabled={feed.isFetchingNextPage}
                onClick={() => void feed.fetchNextPage()}
              >
                {feed.isFetchingNextPage ? "Loading…" : "Show older movements"}
              </button>
            ) : null
          }
        />
      )}

      {open && <PostingDrawer posting={open} onClose={() => setOpen(null)} />}
    </div>
  );
}

function Select({
  label,
  value,
  onChange,
  options,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  options: Array<{ value: string; label: string }>;
}) {
  return (
    <label className="flex min-w-0 flex-col gap-1 text-sm font-semibold text-ink-muted xl:flex-[1_1_11rem]">
      {label}
      <select
        className="min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink"
        value={value}
        onChange={(e) => onChange(e.target.value)}
      >
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
    </label>
  );
}

function DateInput({
  label,
  value,
  min,
  max,
  onChange,
}: {
  label: string;
  value?: string;
  min?: string;
  max?: string;
  onChange: (v: string | undefined) => void;
}) {
  return (
    <label className="flex min-w-0 flex-col gap-1 text-sm font-semibold text-ink-muted xl:flex-[1_1_10rem]">
      {label}
      <input
        type="date"
        value={value ?? ""}
        min={min}
        max={max}
        onChange={(e) => onChange(e.target.value || undefined)}
        className="min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink"
      />
    </label>
  );
}

/** Pick one pack by searching the catalogue; the chosen pack shows as a chip. */
function SkuFilter({
  branchId,
  sku,
  onChange,
}: {
  branchId: string | null;
  sku?: string;
  onChange: (sku: string | undefined) => void;
}) {
  const [q, setQ] = useState("");
  const chosen = useRecord<Sku>("skus", sku ?? null);
  const results = useProductSearch(q, branchId);
  if (sku) {
    return (
      <div className="flex min-w-0 flex-col gap-1 text-sm font-semibold text-ink-muted xl:flex-[2_1_16rem]">
        Pack
        <span className="chip min-h-11 justify-between gap-2 bg-brand-50 px-3 text-sm text-brand-700">
          <span className="truncate">{chosen.data?.display_label ?? "…"}</span>
          <button
            type="button"
            aria-label="Clear pack filter"
            onClick={() => onChange(undefined)}
            className="grid size-7 place-items-center rounded-full hover:bg-brand-100"
          >
            <X aria-hidden className="size-4" />
          </button>
        </span>
      </div>
    );
  }
  const hits = searchable(q) ? (results.data?.items ?? []) : [];
  return (
    <div className="relative flex min-w-0 flex-col gap-1 text-sm font-semibold text-ink-muted xl:flex-[2_1_16rem]">
      <label htmlFor="movements-sku">Pack</label>
      <span className="relative">
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
        />
        <input
          id="movements-sku"
          type="search"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          placeholder="Search a product"
          className="min-h-11 w-full rounded-control border border-line bg-white pr-3 pl-9 font-medium text-ink"
        />
      </span>
      {hits.length > 0 && (
        <ul
          aria-label="Matching packs"
          className="absolute top-full z-30 mt-1 max-h-72 w-full overflow-auto rounded-control border border-line bg-white py-1 font-normal shadow-card"
        >
          {hits.flatMap((h) =>
            h.skus.map((s) => (
              <li key={s.id}>
                <button
                  type="button"
                  className="flex w-full flex-col px-3 py-2 text-left hover:bg-brand-50"
                  onClick={() => {
                    setQ("");
                    onChange(s.id);
                  }}
                >
                  <span className="font-semibold text-ink">{s.display_label}</span>
                  <span className="text-xs text-ink-subtle">{s.stock_code}</span>
                </button>
              </li>
            )),
          )}
        </ul>
      )}
    </div>
  );
}

function Feed({
  items,
  filtered,
  onOpen,
  more,
}: {
  items: PostingSummary[];
  filtered: boolean;
  onOpen: (p: PostingSummary) => void;
  more: ReactNode;
}) {
  if (items.length === 0) {
    return (
      <div className="glass px-6 py-8">
        <StatusScreen icon={ArrowLeftRight} title="No movements">
          <p>{filtered ? "Nothing matches these filters." : "No stock has moved here yet."}</p>
        </StatusScreen>
      </div>
    );
  }
  const today = localToday();
  const days = groupByDay(items);
  return (
    <section aria-label="Movements" className="flex flex-col gap-4">
      {days.map(([day, rows]) => (
        <div key={day} className="flex flex-col gap-2">
          <h2 className="text-sm font-bold tracking-wide text-ink-muted uppercase">
            {dayLabel(day, today)}
          </h2>
          <MovementTable rows={rows} onOpen={onOpen} />
          <MovementCards rows={rows} onOpen={onOpen} />
        </div>
      ))}
      {more && <div className="flex justify-center">{more}</div>}
    </section>
  );
}

function localDay(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function groupByDay(items: PostingSummary[]): Array<[string, PostingSummary[]]> {
  const out: Array<[string, PostingSummary[]]> = [];
  for (const p of items) {
    const day = localDay(p.posted_at);
    const last = out[out.length - 1];
    if (last && last[0] === day) last[1].push(p);
    else out.push([day, [p]]);
  }
  return out;
}

function KindChip({ kind }: { kind: PostingSummary["kind"] }) {
  return (
    <span className={clsx("chip px-2.5 py-0.5 text-xs whitespace-nowrap", KIND_TONE[kind])}>
      {KIND_LABEL[kind]}
    </span>
  );
}

function What({ p }: { p: PostingSummary }) {
  const extra = p.sku_count - p.skus.length;
  return (
    <>
      {p.skus.map((s) => s.label).join(", ") || "—"}
      {extra > 0 && <span className="text-ink-subtle"> +{extra} more</span>}
    </>
  );
}

function StateChip({ p }: { p: PostingSummary }) {
  if (p.reversed_by_posting_id)
    return <span className="chip bg-warning-50 px-2.5 py-0.5 text-xs text-warning">Reversed</span>;
  if (p.reverses_posting_id)
    return <span className="chip bg-line/60 px-2.5 py-0.5 text-xs text-ink-muted">Reversal</span>;
  return null;
}

function MovementTable({
  rows,
  onOpen,
}: {
  rows: PostingSummary[];
  onOpen: (p: PostingSummary) => void;
}) {
  const th = "border-b border-line px-3 py-2.5 text-left whitespace-nowrap";
  const td = "border-b border-line/70 px-3 py-2.5";
  return (
    <div className="relative hidden overflow-x-auto rounded-lg border border-line bg-white md:block">
      <table className="w-full min-w-[56rem] border-collapse text-sm">
        <thead className="bg-brand-50 text-xs font-semibold text-ink-muted">
          <tr>
            <th className={th}>Time</th>
            <th className={th}>Posting</th>
            <th className={th}>Kind</th>
            <th className={clsx(th, "w-full")}>Products</th>
            <th className={clsx(th, "text-right")}>Lines</th>
            <th className={th}>Source</th>
            <th className={th}>By</th>
            <th className={th}>
              <span className="sr-only">State</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((p) => {
            const src = sourceLink(p.source_type, p.source_id, p.document);
            return (
              <tr
                key={p.id}
                onClick={() => onOpen(p)}
                className="cursor-pointer hover:bg-brand-50/50"
              >
                <td className={clsx(td, "whitespace-nowrap text-ink-subtle")}>
                  {new Date(p.posted_at).toLocaleTimeString("en-KE", {
                    hour: "2-digit",
                    minute: "2-digit",
                  })}
                </td>
                <td className={clsx(td, "whitespace-nowrap")}>
                  <button
                    type="button"
                    className="font-bold text-brand-700 hover:underline"
                    onClick={(e) => {
                      e.stopPropagation();
                      onOpen(p);
                    }}
                  >
                    {postingRef(p.site_seq)}
                  </button>
                </td>
                <td className={td}>
                  <KindChip kind={p.kind} />
                </td>
                <td className={clsx(td, "text-ink")}>
                  <What p={p} />
                  {p.reason && <span className="block text-xs text-ink-subtle">{p.reason}</span>}
                </td>
                <td className={clsx(td, "text-right")}>{formatQty(p.line_count)}</td>
                <td className={clsx(td, "whitespace-nowrap")}>
                  {src ? (
                    <Link {...src} className="link" onClick={(e) => e.stopPropagation()}>
                      {p.document?.reference ?? "Open"}
                    </Link>
                  ) : (
                    <span className="text-ink-subtle">—</span>
                  )}
                </td>
                <td className={clsx(td, "whitespace-nowrap")}>{p.posted_by_name}</td>
                <td className={td}>
                  <StateChip p={p} />
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function MovementCards({
  rows,
  onOpen,
}: {
  rows: PostingSummary[];
  onOpen: (p: PostingSummary) => void;
}) {
  return (
    <ul className="flex flex-col gap-2 md:hidden">
      {rows.map((p) => (
        <li key={p.id}>
          <button
            type="button"
            onClick={() => onOpen(p)}
            className="glass flex w-full flex-col gap-1.5 px-4 py-3 text-left"
          >
            <span className="flex flex-wrap items-center gap-2">
              <span className="font-bold text-ink">{postingRef(p.site_seq)}</span>
              <KindChip kind={p.kind} />
              <StateChip p={p} />
            </span>
            <span className="text-sm text-ink">
              <What p={p} />
            </span>
            <span className="text-xs text-ink-subtle">
              {formatDateTime(p.posted_at)} · {p.posted_by_name} · {p.line_count}{" "}
              {p.line_count === 1 ? "line" : "lines"}
              {p.document && ` · ${p.document.reference}`}
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}

/** The posting with its lines: a bottom sheet on a phone, a side panel on wider screens. */
function PostingDrawer({ posting, onClose }: { posting: PostingSummary; onClose: () => void }) {
  const me = useCurrentMe();
  const detail = usePosting(posting.id);
  const src = sourceLink(posting.source_type, posting.source_id, posting.document);
  const canReverse =
    posting.kind === "adjustment" &&
    !posting.reversed_by_posting_id &&
    canAt(me, posting.branch_id, "inventory.adjust.post");
  return (
    <Dialog.Root open onOpenChange={(o) => !o && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-40 bg-ink/30 backdrop-blur-[2px]" />
        <Dialog.Content
          aria-describedby={undefined}
          className="fixed inset-x-0 bottom-0 z-50 max-h-[85dvh] overflow-y-auto rounded-t-3xl bg-white px-4 pt-4 pb-[max(1.25rem,env(safe-area-inset-bottom))] shadow-card md:inset-y-0 md:right-0 md:left-auto md:max-h-none md:w-[34rem] md:rounded-l-3xl md:rounded-tr-none md:px-6"
        >
          <div className="mb-3 flex items-start justify-between gap-3">
            <div className="min-w-0">
              <Dialog.Title className="text-xl font-extrabold text-ink">
                Posting {postingRef(posting.site_seq)}
              </Dialog.Title>
              <p className="mt-1 flex flex-wrap items-center gap-2 text-sm">
                <KindChip kind={posting.kind} />
                <StateChip p={posting} />
              </p>
            </div>
            <Dialog.Close className="btn btn-ghost min-h-11 px-3" aria-label="Close">
              <X className="size-5" />
            </Dialog.Close>
          </div>
          <dl className="mb-4 grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
            <dt className="font-semibold text-ink-subtle">Posted</dt>
            <dd>
              {formatDateTime(posting.posted_at)} by {posting.posted_by_name}
            </dd>
            {posting.reason && (
              <>
                <dt className="font-semibold text-ink-subtle">Reason</dt>
                <dd className="break-words">{posting.reason}</dd>
              </>
            )}
            {src && (
              <>
                <dt className="font-semibold text-ink-subtle">Source</dt>
                <dd>
                  <Link {...src} className="link">
                    {posting.document
                      ? `Open ${posting.document.reference} →`
                      : "Open the document →"}
                  </Link>
                </dd>
              </>
            )}
          </dl>
          {detail.isPending ? (
            <Loading />
          ) : detail.error ? (
            <ErrorNotice error={detail.error} />
          ) : (
            <ul
              aria-label="Lines"
              className="divide-y divide-line rounded-control border border-line"
            >
              {detail.data.lines.map((l) => (
                <li key={l.line_no} className="flex items-start justify-between gap-3 px-3 py-2.5">
                  <span className="min-w-0 text-sm">
                    <LineSku skuId={l.sku_id} />
                    <span className="block text-xs text-ink-subtle">
                      {l.batch
                        ? `Batch ${l.batch.lot_number} · exp ${formatDate(l.batch.expires_on, l.batch.expiry_precision)} · `
                        : ""}
                      {BUCKET_LABEL[l.bucket]}
                    </span>
                  </span>
                  <span
                    className={clsx(
                      "shrink-0 text-right font-bold",
                      l.quantity < 0 ? "text-danger" : "text-success",
                    )}
                  >
                    {signed(l.quantity)}
                    {l.sku_uom_id && (
                      <span className="block text-xs font-normal text-ink-subtle">
                        entered as {l.entered_quantity} {l.entered_unit}
                      </span>
                    )}
                  </span>
                </li>
              ))}
            </ul>
          )}
          {canReverse && (
            <div className="mt-4">
              <ReverseForm postingId={posting.id} />
            </div>
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function LineSku({ skuId }: { skuId: string }) {
  const sku = useRecord<Sku>("skus", skuId);
  return (
    <span className="font-semibold text-ink">
      {sku.data ? `${sku.data.display_label} (${sku.data.base_unit})` : "…"}
    </span>
  );
}
