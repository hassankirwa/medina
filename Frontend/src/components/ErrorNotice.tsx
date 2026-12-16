import { AlertTriangle } from "lucide-react";
import { ApiError } from "../api/client";

const FRIENDLY: Record<string, string> = {
  VERSION_CONFLICT: "This record changed since you opened it. Reload to see the latest.",
  SELF_APPROVAL: "You can't review your own work. Someone else must do it.",
  FORBIDDEN: "Your roles don't allow this.",
  NOT_FOUND: "This record doesn't exist, or you can't see it.",
  STOCK_FROZEN:
    "This stock is frozen for a stock count. It can't move until the count is approved or cancelled, or its reviewer lifts the freeze.",
};

/** An API error as people read it: the message, plus the request ID for support (rule 8). */
export function ErrorNotice({
  error,
  className,
  friendly,
}: {
  error: unknown;
  className?: string;
  /** A screen's own words for some codes, ahead of the shared ones. */
  friendly?: Record<string, string>;
}) {
  if (!error) return null;
  const api = error instanceof ApiError ? error : null;
  const words = api ? (friendly?.[api.code] ?? FRIENDLY[api.code]) : undefined;
  const message =
    (api && words && api.code !== "VALIDATION_FAILED" ? words : null) ??
    (error instanceof Error ? error.message : "Something went wrong.");
  return (
    <div
      role="alert"
      className={`flex items-start gap-3 rounded-control bg-danger-50 px-4 py-3 text-sm text-danger ${className ?? ""}`}
    >
      <AlertTriangle aria-hidden className="mt-0.5 size-5 shrink-0" />
      <div className="min-w-0">
        <p className="font-semibold">{message}</p>
        {api && api.message !== message && api.code !== "NETWORK" && (
          <p className="mt-0.5 text-danger/90">{api.message}</p>
        )}
        {api?.requestId && (
          <p className="mt-1 text-xs text-ink-subtle">
            {api.code} · request {api.requestId}
          </p>
        )}
      </div>
    </div>
  );
}
