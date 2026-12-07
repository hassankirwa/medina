//! Catalogue review queue (Appendix A.5): every record in review, oldest first,
//! across record types. The user's own submissions are marked: someone else
//! must review them.

import { Link } from "@tanstack/react-router";
import { useQueries } from "@tanstack/react-query";
import { ChevronRight, ClipboardCheck } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { StatusScreen } from "../../components/StatusScreen";
import { useCurrentMe } from "../me/MeContext";
import { catalogueKey, fetchAll, type CatalogueRecord } from "./api";
import { approvalFor, COLLECTIONS, formatDateTime, recordTitle } from "./labels";
import { Loading, NoAccess, ProductsShell } from "./ProductsShell";
import { useCatalogueAccess } from "./access";

export function ReviewQueuePage() {
  const access = useCatalogueAccess();
  return (
    <ProductsShell tab="review" crumbs={[{ label: "Review queue" }]}>
      {access.approve ? <Queue /> : <NoAccess what="catalogue review" />}
    </ProductsShell>
  );
}

function Queue() {
  const me = useCurrentMe();
  const results = useQueries({
    queries: COLLECTIONS.map((c) => ({
      queryKey: [...catalogueKey, "all", c.id, { status: "in_review" }],
      queryFn: () => fetchAll(c.id, { status: "in_review" }),
    })),
  });
  const pending = results.some((r) => r.isPending);
  const error = results.find((r) => r.error)?.error;
  const rows = COLLECTIONS.flatMap((c, i) =>
    (results[i]?.data ?? []).map((record) => ({ collection: c, record })),
  ).sort((a, b) => (a.record.submitted_at ?? "").localeCompare(b.record.submitted_at ?? ""));
  const forMe = rows.filter((r) => approvalFor(r.record, me.user_id).allowed);
  const mine = rows.filter((r) => !approvalFor(r.record, me.user_id).allowed);

  return (
    <div className="mx-auto max-w-4xl">
      <h1 className="text-3xl font-extrabold tracking-tight">Review queue</h1>
      <p className="mt-1">
        Check each record against its source, then approve it or send it back with a comment.
      </p>
      {error ? <ErrorNotice error={error} className="mt-4" /> : null}
      {pending ? (
        <Loading />
      ) : rows.length === 0 ? (
        <div className="glass mx-auto mt-6 max-w-md px-6 py-8">
          <StatusScreen icon={ClipboardCheck} tone="success" title="Nothing to review">
            <p>Records appear here when someone submits them for review.</p>
          </StatusScreen>
        </div>
      ) : (
        <>
          <QueueList
            title={`Waiting for you (${forMe.length})`}
            rows={forMe}
            empty="Nothing waiting for you."
          />
          {mine.length > 0 && (
            <QueueList
              title={`Your submissions (${mine.length})`}
              rows={mine}
              note="Someone else must review these."
            />
          )}
        </>
      )}
    </div>
  );
}

function QueueList({
  title,
  rows,
  empty,
  note,
}: {
  title: string;
  rows: Array<{ collection: (typeof COLLECTIONS)[number]; record: CatalogueRecord }>;
  empty?: string;
  note?: string;
}) {
  return (
    <section className="mt-8">
      <h2 className="text-xl font-bold">{title}</h2>
      {note && <p className="text-sm">{note}</p>}
      {rows.length === 0 ? (
        <p className="mt-2 text-sm text-ink-subtle">{empty}</p>
      ) : (
        <ul aria-label={title} className="glass mt-3 divide-y divide-line overflow-hidden">
          {rows.map(({ collection, record }) => (
            <li key={record.id}>
              <Link
                to="/products/catalogue/$collection/$recordId"
                params={{ collection: collection.id, recordId: record.id }}
                className="flex min-h-16 items-center gap-3 px-4 py-3 transition hover:bg-brand-50/60 sm:px-5"
              >
                <span className="chip shrink-0 bg-brand-50 px-2.5 py-0.5 text-xs text-brand-700">
                  {collection.singular}
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block truncate font-semibold text-ink">
                    {recordTitle(record)}
                  </span>
                  {record.submitted_at && (
                    <span className="block text-xs text-ink-subtle">
                      submitted {formatDateTime(record.submitted_at)}
                    </span>
                  )}
                </span>
                <ChevronRight aria-hidden className="size-5 shrink-0 text-ink-subtle" />
              </Link>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
