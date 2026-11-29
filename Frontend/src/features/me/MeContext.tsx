import { createContext, useContext } from "react";
import type { Me } from "../../api/client";

export const MeContext = createContext<Me | null>(null);

/** The signed-in user's workspace; only inside the authenticated part of the app. */
export function useCurrentMe(): Me {
  const me = useContext(MeContext);
  if (!me) throw new Error("useCurrentMe must be used inside the signed-in app");
  return me;
}
