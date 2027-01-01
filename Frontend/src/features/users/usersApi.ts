//! Members of the organization, and the emails that let them choose a password. Medina never
//! shows or sends a password: Keycloak emails the person a link.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";

export type Member = Schemas["MemberDto"];

const membersKey = ["users", "members"] as const;
const PAGE = 200;

export interface Members {
  items: Member[];
  emails: boolean;
}

/** Everyone, page after page: the list is searched on screen. Asks again while an email is on
 *  its way. */
export function useMembers(enabled: boolean) {
  return useQuery<Members, ApiError>({
    queryKey: [...membersKey, "list"],
    queryFn: async () => {
      const items: Member[] = [];
      let after: string | undefined;
      for (;;) {
        const page = await call(
          api.GET("/api/v1/users", { params: { query: { limit: PAGE, after } } }),
        );
        items.push(...page.items);
        if (!page.next_cursor) return { items, emails: page.login_emails_enabled };
        after = page.next_cursor;
      }
    },
    enabled,
    refetchInterval: (q) =>
      q.state.data?.items.some((m) => m.login_email?.status === "pending") ? 3000 : false,
  });
}

export function useRoles(enabled: boolean) {
  return useQuery<Schemas["RoleDto"][], ApiError>({
    queryKey: ["users", "roles"],
    queryFn: () => call(api.GET("/api/v1/roles")),
    enabled,
    staleTime: Infinity,
  });
}

/** One Idempotency-Key per press of the confirm button's dialog. */
export function useSendLoginEmail() {
  const qc = useQueryClient();
  return useMutation<Member, ApiError, { id: string; key: string }>({
    mutationFn: ({ id, key }) =>
      call(
        api.POST("/api/v1/users/{user_id}/login-email", {
          params: { path: { user_id: id }, header: { "Idempotency-Key": key } },
        }),
      ),
    onSettled: () => qc.invalidateQueries({ queryKey: membersKey }),
  });
}
