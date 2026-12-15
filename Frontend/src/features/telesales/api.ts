//! Telesales calls (plan `sales-orders` phase 4): the call desk, call records (start, end with
//! outcome and linked order), callbacks (schedule, reschedule, start, complete with the next
//! one, cancel) and the lists behind the call history and the customer's Calls tab. Every
//! write sends one Idempotency-Key per intent.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";

export type CallRecord = Schemas["CallDto"];
export type Callback = Schemas["CallbackDto"];
export type Desk = Schemas["DeskDto"];
export type CallPage = Schemas["CallPage"];
export type CallOutcome = Schemas["CallOutcomeDto"];
export type CallDirection = Schemas["CallDirectionDto"];
export type CallbackStatus = Schemas["CallbackStatusDto"];

export const telesalesKey = ["telesales"] as const;

export function useDesk(siteId?: string, enabled = true) {
  return useQuery<Desk, ApiError>({
    enabled,
    queryKey: [...telesalesKey, "desk", siteId ?? "first"],
    queryFn: () =>
      call(
        api.GET("/api/v1/telesales/desk", {
          params: { query: siteId ? { site_id: siteId } : {} },
        }),
      ),
    // The buckets move with the clock.
    refetchInterval: 60_000,
  });
}

export interface CallFilter {
  customer_id?: string;
  mine?: boolean;
  limit?: number;
}

export function useCalls(filter: CallFilter, enabled = true) {
  return useQuery<CallPage, ApiError>({
    queryKey: [...telesalesKey, "calls", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/calls", {
          params: {
            query: {
              ...(filter.customer_id ? { customer_id: filter.customer_id } : {}),
              ...(filter.mine ? { mine: true } : {}),
              limit: filter.limit ?? 50,
            },
          },
        }),
      ),
    placeholderData: keepPreviousData,
    enabled,
  });
}

export function useCall(id: string) {
  return useQuery<CallRecord, ApiError>({
    queryKey: [...telesalesKey, "call", id],
    queryFn: () => call(api.GET("/api/v1/calls/{call_id}", { params: { path: { call_id: id } } })),
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export interface CallbackFilter {
  customer_id?: string;
  mine?: boolean;
  state?: "open" | "closed";
  limit?: number;
}

export function useCallbacks(filter: CallbackFilter, enabled = true) {
  return useQuery<Callback[], ApiError>({
    queryKey: [...telesalesKey, "callbacks", filter],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/callbacks", {
            params: {
              query: {
                ...(filter.customer_id ? { customer_id: filter.customer_id } : {}),
                ...(filter.mine ? { mine: true } : {}),
                ...(filter.state ? { state: filter.state } : {}),
                limit: filter.limit ?? 100,
              },
            },
          }),
        )
      ).items,
    placeholderData: keepPreviousData,
    enabled,
  });
}

function useSaved() {
  const qc = useQueryClient();
  return () => void qc.invalidateQueries({ queryKey: telesalesKey });
}

const header = (key: string) => ({ header: { "Idempotency-Key": key } });

export function useStartCall() {
  const saved = useSaved();
  return useMutation<CallRecord, ApiError, { body: Schemas["StartCallRequest"]; key: string }>({
    mutationFn: ({ body, key }) => call(api.POST("/api/v1/calls", { params: header(key), body })),
    onSuccess: saved,
  });
}

export function useEndCall(id: string) {
  const saved = useSaved();
  const qc = useQueryClient();
  return useMutation<CallRecord, ApiError, { body: Schemas["EndCallRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/calls/{call_id}/end", {
          params: { path: { call_id: id }, ...header(key) },
          body,
        }),
      ),
    onSuccess: (_, { body }) => {
      saved();
      // The order taken in the call lists it.
      if (body.order_id)
        void qc.invalidateQueries({ queryKey: ["sales-orders", "one", body.order_id] });
    },
  });
}

export function useCreateCallback() {
  const saved = useSaved();
  return useMutation<Callback, ApiError, { body: Schemas["CallbackRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(api.POST("/api/v1/callbacks", { params: header(key), body })),
    onSuccess: saved,
  });
}

export function useChangeCallback(id: string) {
  const saved = useSaved();
  return useMutation<Callback, ApiError, { body: Schemas["ChangeCallbackRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.PUT("/api/v1/callbacks/{callback_id}", {
          params: { path: { callback_id: id }, ...header(key) },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useStartCallback(id: string) {
  const saved = useSaved();
  return useMutation<Callback, ApiError, { version: number; key: string }>({
    mutationFn: ({ version, key }) =>
      call(
        api.POST("/api/v1/callbacks/{callback_id}/start", {
          params: { path: { callback_id: id }, ...header(key) },
          body: { expected_version: version },
        }),
      ),
    onSuccess: saved,
  });
}

export function useCompleteCallback(id: string) {
  const saved = useSaved();
  return useMutation<Callback, ApiError, { body: Schemas["CompleteCallbackRequest"]; key: string }>(
    {
      mutationFn: ({ body, key }) =>
        call(
          api.POST("/api/v1/callbacks/{callback_id}/complete", {
            params: { path: { callback_id: id }, ...header(key) },
            body,
          }),
        ),
      onSuccess: saved,
    },
  );
}

export function useCancelCallback(id: string) {
  const saved = useSaved();
  return useMutation<Callback, ApiError, { body: Schemas["CancelCallbackRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/callbacks/{callback_id}/cancel", {
          params: { path: { callback_id: id }, ...header(key) },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useCallbackRecord(id: string | null | undefined) {
  return useQuery<Callback, ApiError>({
    queryKey: [...telesalesKey, "callback", id],
    queryFn: () =>
      call(api.GET("/api/v1/callbacks/{callback_id}", { params: { path: { callback_id: id! } } })),
    enabled: !!id,
  });
}
