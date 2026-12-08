//! Design ST "stale edit", shared by the customer screens.

import type { ApiError } from "../../api/client";

/** Design ST "stale edit": someone else changed the customer first. */
export function StaleNotice({ onReload, error }: { onReload: () => void; error?: ApiError }) {
  return (
    <div
      role="alert"
      className="flex flex-col gap-2 rounded-control bg-warning-50 px-4 py-3 text-sm text-warning sm:flex-row sm:items-center sm:justify-between"
    >
      <p className="font-semibold">
        Someone changed this customer. Reload to see their changes.
        {error?.requestId && (
          <span className="block text-xs font-normal text-ink-subtle">
            request {error.requestId}
          </span>
        )}
      </p>
      <button type="button" className="btn btn-outline shrink-0" onClick={onReload}>
        Reload
      </button>
    </div>
  );
}
