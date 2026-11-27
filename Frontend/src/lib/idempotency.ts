//! One Idempotency-Key per user intent (FRONTEND_PLAN §6 rule 4). The same key is
//! reused on retry and double clicks, so the API never creates or applies twice.
//! Call `renew()` once the intent has succeeded and a new one can start.

import { useCallback, useRef } from "react";

export function newIdempotencyKey(): string {
  return crypto.randomUUID();
}

export function useIdempotencyKey(): { key: () => string; renew: () => void } {
  const ref = useRef<string | null>(null);
  const key = useCallback(() => {
    ref.current ??= newIdempotencyKey();
    return ref.current;
  }, []);
  const renew = useCallback(() => {
    ref.current = null;
  }, []);
  return { key, renew };
}
