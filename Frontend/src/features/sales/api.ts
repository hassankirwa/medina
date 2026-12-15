//! Sales order calls (plan `sales-orders` phase 3, API from phase 2): the list with its filters,
//! one order, writing a draft (whole draft, `expected_version` on an edit), confirming,
//! deciding an exception, cancelling, extending the hold, allocating a backorder, and the
//! backorders list. Every write sends one Idempotency-Key per intent.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { customersKey } from "../customers/api";
import { tasksKey } from "../tasks/api";

export type SalesOrder = Schemas["SalesOrderDto"];
export type SalesOrderSummary = Schemas["SalesOrderSummaryDto"];
export type SalesOrderPage = Schemas["SalesOrderPage"];
export type OrderLine = Schemas["OrderLineDto"];
export type OrderException = Schemas["OrderExceptionDto"];
export type OrderPreview = Schemas["OrderPreviewDto"];
export type LinePreview = Schemas["LinePreviewDto"];
export type CreditPreview = Schemas["CreditPreviewDto"];
export type OrderStatus = Schemas["OrderStatusDto"];
export type OrderChannel = Schemas["OrderChannelDto"];
export type Fulfilment = Schemas["FulfilmentDto"];
export type ShortAction = Schemas["ShortActionDto"];
export type ExceptionKind = Schemas["ExceptionKindDto"];
export type DraftOrderRequest = Schemas["DraftOrderRequest"];
export type DraftLineRequest = Schemas["DraftLineRequest"];
export type Backorder = Schemas["BackorderDto"];
export type OrderAttachment = Schemas["OrderAttachmentDto"];
export type OrderCall = Schemas["OrderCallDto"];
export type OrderEvent = Schemas["OrderEventDto"];
export type ChangeDeliveryRequest = Schemas["ChangeDeliveryRequest"];

export const ordersKey = ["sales-orders"] as const;

export interface OrderFilter {
  status?: OrderStatus;
  channel?: OrderChannel;
  site_id?: string;
  customer_id?: string;
  mine?: boolean;
  from?: string;
  to?: string;
  backordered?: boolean;
  salesperson_id?: string;
  /** Order code, customer code or name, customer PO or source reference (the API matches). */
  q?: string;
  limit?: number;
}

export function useSalesOrders(filter: OrderFilter, enabled = true) {
  return useQuery<SalesOrderPage, ApiError>({
    queryKey: [...ordersKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/sales-orders", {
          params: {
            query: {
              ...(filter.status ? { status: filter.status } : {}),
              ...(filter.channel ? { channel: filter.channel } : {}),
              ...(filter.site_id ? { site_id: filter.site_id } : {}),
              ...(filter.customer_id ? { customer_id: filter.customer_id } : {}),
              ...(filter.mine ? { mine: true } : {}),
              ...(filter.from ? { from: filter.from } : {}),
              ...(filter.to ? { to: filter.to } : {}),
              ...(filter.backordered ? { backordered: true } : {}),
              ...(filter.salesperson_id ? { salesperson_id: filter.salesperson_id } : {}),
              ...(filter.q ? { q: filter.q } : {}),
              limit: filter.limit ?? 50,
            },
          },
        }),
      ),
    placeholderData: keepPreviousData,
    enabled,
  });
}

export function useSalesOrder(id: string) {
  return useQuery<SalesOrder, ApiError>({
    queryKey: [...ordersKey, "one", id],
    queryFn: () =>
      call(api.GET("/api/v1/sales-orders/{order_id}", { params: { path: { order_id: id } } })),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useBackorders(siteId?: string) {
  return useQuery<Backorder[], ApiError>({
    queryKey: [...ordersKey, "backorders", siteId ?? "all"],
    queryFn: () =>
      call(
        api.GET("/api/v1/sales-orders/backorders", {
          params: { query: siteId ? { site_id: siteId } : {} },
        }),
      ),
  });
}

/** After any write: the order as returned, the lists, and the customer's credit figures. */
function useSaved() {
  const qc = useQueryClient();
  return (o: SalesOrder) => {
    qc.setQueryData([...ordersKey, "one", o.id], o);
    void qc.invalidateQueries({ queryKey: [...ordersKey, "list"] });
    void qc.invalidateQueries({ queryKey: [...ordersKey, "backorders"] });
    void qc.invalidateQueries({ queryKey: customersKey });
    void qc.invalidateQueries({ queryKey: tasksKey });
  };
}

export function useCreateOrder() {
  const saved = useSaved();
  return useMutation<SalesOrder, ApiError, { body: DraftOrderRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/sales-orders", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useReplaceOrder(id: string) {
  const saved = useSaved();
  return useMutation<SalesOrder, ApiError, { body: DraftOrderRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.PUT("/api/v1/sales-orders/{order_id}", {
          params: { path: { order_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useConfirmOrder(id: string) {
  const saved = useSaved();
  return useMutation<SalesOrder, ApiError, { body: Schemas["ConfirmRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/confirm", {
          params: { path: { order_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useDecideException(id: string) {
  const saved = useSaved();
  return useMutation<
    SalesOrder,
    ApiError,
    { exceptionId: string; body: Schemas["DecisionRequest"]; key: string }
  >({
    mutationFn: ({ exceptionId, body, key }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/exceptions/{exception_id}/decision", {
          params: {
            path: { order_id: id, exception_id: exceptionId },
            header: { "Idempotency-Key": key },
          },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useCancelOrder(id: string) {
  const saved = useSaved();
  return useMutation<SalesOrder, ApiError, { body: Schemas["CancelRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/cancel", {
          params: { path: { order_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useExtendHold(id: string) {
  const saved = useSaved();
  return useMutation<SalesOrder, ApiError, { expected_version: number; key: string }>({
    mutationFn: ({ expected_version, key }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/extend-hold", {
          params: { path: { order_id: id }, header: { "Idempotency-Key": key } },
          body: { expected_version },
        }),
      ),
    onSuccess: saved,
  });
}

export function useAllocateLine() {
  const saved = useSaved();
  return useMutation<
    SalesOrder,
    ApiError,
    { orderId: string; lineNo: number; expected_version: number; quantity?: number; key: string }
  >({
    mutationFn: ({ orderId, lineNo, expected_version, quantity, key }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/lines/{line_no}/allocate", {
          params: {
            path: { order_id: orderId, line_no: lineNo },
            header: { "Idempotency-Key": key },
          },
          body: { expected_version, ...(quantity ? { quantity } : {}) },
        }),
      ),
    onSuccess: saved,
  });
}

/** A backorder line's cancel goes through the order's cancel with its line number. */
export function useCancelLine() {
  const saved = useSaved();
  return useMutation<
    SalesOrder,
    ApiError,
    { orderId: string; body: Schemas["CancelRequest"]; key: string }
  >({
    mutationFn: ({ orderId, body, key }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/cancel", {
          params: { path: { order_id: orderId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

/** The order's history from the audit log, oldest first (read again whenever the order's
 *  version moves, so any change made from the page shows). */
export function useOrderEvents(id: string, version?: number) {
  return useQuery<OrderEvent[], ApiError>({
    queryKey: [...ordersKey, "events", id, version],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/sales-orders/{order_id}/events", {
            params: { path: { order_id: id } },
          }),
        )
      ).items,
    enabled: !!id,
  });
}

/** A confirmed order's delivery: one of the customer's addresses, or collect. */
export function useChangeDelivery(id: string) {
  const saved = useSaved();
  const qc = useQueryClient();
  return useMutation<SalesOrder, ApiError, { body: ChangeDeliveryRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/delivery", {
          params: { path: { order_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: (o) => {
      saved(o);
      void qc.invalidateQueries({ queryKey: [...ordersKey, "events", o.id] });
    },
  });
}

/** Keeps a file with the order (the customer's PO, a photo of the request): the body is the
 *  file's bytes. */
export function useUploadAttachment() {
  const qc = useQueryClient();
  return useMutation<OrderAttachment, ApiError, { orderId: string; file: File }>({
    mutationFn: ({ orderId, file }) =>
      call(
        api.POST("/api/v1/sales-orders/{order_id}/attachments", {
          params: { path: { order_id: orderId }, query: { file_name: file.name } },
          body: file as unknown as number[],
          bodySerializer: (b: unknown) => b as BodyInit,
          headers: { "Content-Type": "application/octet-stream" },
        }),
      ),
    onSuccess: (_, { orderId }) => {
      void qc.invalidateQueries({ queryKey: [...ordersKey, "one", orderId] });
      void qc.invalidateQueries({ queryKey: [...ordersKey, "events", orderId] });
    },
  });
}

/** Opens a file kept with an order in a new tab (fetched with the session, then shown). */
export function useViewAttachment(orderId: string) {
  return useMutation<string, ApiError, OrderAttachment>({
    mutationFn: async (a) => {
      // The tab opens on the click, so the browser doesn't block it as a pop-up.
      const tab = window.open("", "_blank");
      const blob = await call<Blob>(
        api
          .GET("/api/v1/sales-orders/{order_id}/attachments/{attachment_id}/content", {
            params: { path: { order_id: orderId, attachment_id: a.id } },
            parseAs: "blob",
          })
          .then((r) => r as unknown as { data?: Blob; error?: unknown; response: Response }),
      ).catch((e: unknown) => {
        tab?.close();
        throw e;
      });
      const url = URL.createObjectURL(new Blob([blob], { type: a.content_type }));
      if (tab) tab.location.href = url;
      else window.open(url, "_blank");
      return url;
    },
  });
}

export type SearchHit = Schemas["SearchHitDto"];
export type DosageForm = NonNullable<SearchHit["dosage_form"]>;

export interface MedicineFilter {
  q: string;
  /** The location whose stock is shown (and `available_only` checks). */
  branchId: string;
  form?: DosageForm;
  strength?: string;
  availableOnly?: boolean;
}

/** Order entry's "Find medicines": matches first, then alternatives (same active ingredients
 *  at the same strengths), with stock at the location. Two letters or digits at least. */
export function useMedicineSearch(f: MedicineFilter) {
  const q = f.q.trim();
  return useQuery<Schemas["SearchResultsDto"], ApiError>({
    queryKey: ["search", "order-entry", { ...f, q }],
    queryFn: () =>
      call(
        api.GET("/api/v1/catalogue/search", {
          params: {
            query: {
              q,
              limit: 20,
              alternatives: true,
              ...(f.branchId ? { branch_id: f.branchId } : {}),
              ...(f.form ? { dosage_form: f.form } : {}),
              ...(f.strength ? { strength: f.strength } : {}),
              ...(f.availableOnly && f.branchId ? { available_only: true } : {}),
            },
          },
        }),
      ),
    enabled: (q.match(/[\p{L}\p{N}]/gu)?.length ?? 0) >= 2,
    placeholderData: keepPreviousData,
  });
}

/** The organization's members, for "Received by" and "Salesperson" (needs
 *  `identity.user.read`; otherwise the screens offer the salespeople seen on orders). */
export function useMembers(enabled: boolean) {
  return useQuery<Array<{ id: string; name: string }>, ApiError>({
    queryKey: ["members", "for-orders"],
    queryFn: async () =>
      (await call(api.GET("/api/v1/users", { params: { query: { limit: 200 } } }))).items
        .filter((m) => m.membership_status === "active")
        .map((m) => ({ id: m.user_id, name: m.display_name })),
    enabled,
    staleTime: 5 * 60_000,
  });
}
