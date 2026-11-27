//! Record history (Appendix A.5): the audit trail of one record, newest first.
//! Needs `audit.read`; others see the review timeline on the record itself.

import { ScrollText } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { useAuditTrail } from "./api";
import { actionLabel, formatDateTime, humanize } from "./labels";
import { Loading } from "./ProductsShell";

export function History({ objectId }: { objectId: string }) {
  const me = useCurrentMe();
  const trail = useAuditTrail(objectId, true);
  const events = [...(trail.data ?? [])].sort((a, b) => b.occurred_at.localeCompare(a.occurred_at));
  return (
    <section aria-labelledby="history-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="history-heading" className="mb-3 flex items-center gap-2 text-xl font-bold">
        <ScrollText aria-hidden className="size-5" /> History
      </h2>
      {trail.isPending ? (
        <Loading />
      ) : trail.error ? (
        <ErrorNotice error={trail.error} />
      ) : events.length === 0 ? (
        <p className="text-sm text-ink-subtle">No recorded changes.</p>
      ) : (
        <ol className="relative space-y-4 border-l-2 border-line pl-5">
          {events.map((e) => (
            <li key={e.id} className="relative">
              <span
                aria-hidden
                className="absolute top-1.5 -left-[1.6rem] size-3 rounded-full bg-brand-500 ring-4 ring-white"
              />
              <p className="font-semibold text-ink">{actionLabel(e.action)}</p>
              <p className="text-sm">
                {formatDateTime(e.occurred_at)} ·{" "}
                {e.actor_user_id === me.user_id
                  ? "you"
                  : (e.actor_label ??
                    (e.actor_type === "user" ? "another user" : humanize(e.actor_type)))}
              </p>
              {e.reason && <p className="mt-1 text-sm italic">“{e.reason}”</p>}
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}
