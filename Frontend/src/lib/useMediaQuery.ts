import { useSyncExternalStore } from "react";

/** True while the media query matches. `sm` = 640px, the phone/tablet boundary (plan §2.5). */
export function useMediaQuery(query: string): boolean {
  return useSyncExternalStore(
    (onChange) => {
      const mql = window.matchMedia(query);
      mql.addEventListener("change", onChange);
      return () => mql.removeEventListener("change", onChange);
    },
    () => window.matchMedia(query).matches,
    () => true,
  );
}

export const useIsPhone = () => !useMediaQuery("(min-width: 640px)");
