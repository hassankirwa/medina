import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Me } from "../../api/client";

export const meKey = ["me"] as const;

export function useMe() {
  return useQuery<Me, ApiError>({
    queryKey: meKey,
    queryFn: () => call(api.GET("/api/v1/me")),
    staleTime: 60_000,
    // Account problems and expired sessions are answers, not glitches: don't retry them.
    retry: (count, error) => error.isNetwork && count < 2,
  });
}

export function useSelectWorkingBranch() {
  const qc = useQueryClient();
  return useMutation<Me, ApiError, string>({
    mutationFn: (branchId) =>
      call(api.PUT("/api/v1/me/working-branch", { body: { branch_id: branchId } })),
    onSuccess: (me) => {
      qc.setQueryData(meKey, me);
      // Everything else is scoped to the branch: refetch it for the new one.
      void qc.invalidateQueries({ predicate: (q) => q.queryKey[0] !== meKey[0] });
    },
  });
}
