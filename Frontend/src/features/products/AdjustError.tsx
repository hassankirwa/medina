import { AlertTriangle } from "lucide-react";
import type { ApiError } from "../../api/client";
import { adjustErrorTitle } from "./stockAdjust";

/** An adjustment or reversal refusal in plain words, with the API's own message and
 *  the request ID for support. */
export function AdjustError({ error }: { error: ApiError }) {
  const title = error.isNetwork ? error.message : adjustErrorTitle(error);
  return (
    <div
      role="alert"
      className="flex items-start gap-3 rounded-control bg-danger-50 px-4 py-3 text-sm text-danger"
    >
      <AlertTriangle aria-hidden className="mt-0.5 size-5 shrink-0" />
      <div className="min-w-0 break-words">
        <p className="font-semibold">{title}</p>
        {!error.isNetwork && error.message !== title && (
          <p className="mt-0.5 text-danger/90">{error.message}</p>
        )}
        {error.requestId && (
          <p className="mt-1 text-xs text-ink-subtle">
            {error.code} · request {error.requestId}
          </p>
        )}
      </div>
    </div>
  );
}
