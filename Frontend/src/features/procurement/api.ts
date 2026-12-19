//! Supplier, purchase order, goods receipt and quality-release calls.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { fileNameOf, saveFile } from "../products/pricingApi";
import { searchable } from "../products/api";
import { orderNumber } from "./labels";

export type Supplier = Schemas["SupplierDto"];
export type SupplierPage = Schemas["SupplierPage"];
export type SupplierBody = Schemas["SupplierRequest"];
export type SupplierPatch = Schemas["SupplierPatch"];
export type Contact = Schemas["ContactDto"];
export type SupplierItem = Schemas["SupplierItemDto"];
export type SupplierOffer = Schemas["SupplierOfferDto"];
export type SupplierItemPage = Schemas["SupplierItemPage"];
export type SupplierItemBody = Schemas["SupplierItemRequest"];
export type SupplierItemPatch = Schemas["SupplierItemPatch"];
export type Order = Schemas["PurchaseOrderDto"];
export type OrderPage = Schemas["PurchaseOrderPage"];
export type OrderLine = Schemas["PurchaseOrderLineDto"];
export type OrderStatus = Schemas["PurchaseOrderStatusDto"];
export type OrderBody = Schemas["PurchaseOrderRequest"];
export type OrderPatch = Schemas["PurchaseOrderPatch"];
export type OrderLineBody = Schemas["OrderLineRequest"];
export type OrderStep = Schemas["OrderStepPath"];
export type StepBody = Schemas["OrderStepRequest"];
export type IssueMethod = Schemas["IssueMethodDto"];
export type OrderDocument = Schemas["PurchaseOrderDocumentDto"];
export type OrderRecipient = Schemas["OrderDocumentRecipientDto"];
export type OrderEmailDraft = Schemas["OrderEmailDraftDto"];
export type OrderEmail = Schemas["OrderEmailDto"];
export type SendOrderEmailBody = Schemas["SendOrderEmailRequest"];
export type Receipt = Schemas["GoodsReceiptDto"];
export type ReceiptPage = Schemas["GoodsReceiptPage"];
export type ReceiptLine = Schemas["ReceiptLineDto"];
export type ReceiptBody = Schemas["GoodsReceiptRequest"];
export type ReceiptPatch = Schemas["GoodsReceiptPatch"];
export type ReceiptLineBody = Schemas["ReceiptLineRequest"];
export type Decision = Schemas["QualityDecisionDto"];
export type DecisionBody = Schemas["QualityDecisionRequest"];
export type Location = Schemas["LocationDto"];

export const procurementKey = ["procurement"] as const;
const PAGE = 25;

// ---------------------------------------------------------------- suppliers

export interface SupplierFilter {
  q?: string;
  active?: boolean;
  blocked?: boolean;
  after?: string;
  limit?: number;
}

export function useSuppliers(filter: SupplierFilter, enabled = true) {
  return useQuery<SupplierPage, ApiError>({
    queryKey: [...procurementKey, "suppliers", filter],
    queryFn: () =>
      call(api.GET("/api/v1/suppliers", { params: { query: { limit: PAGE, ...filter } } })),
    placeholderData: keepPreviousData,
    enabled,
  });
}

export function useSupplier(id: string | null | undefined) {
  return useQuery<Supplier, ApiError>({
    queryKey: [...procurementKey, "supplier", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/suppliers/{supplier_id}", {
          params: { path: { supplier_id: id as string } },
        }),
      ),
    enabled: !!id,
  });
}

export function useCreateSupplier() {
  const qc = useQueryClient();
  return useMutation<Supplier, ApiError, { body: SupplierBody; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/suppliers", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: procurementKey }),
  });
}

export function useUpdateSupplier(id: string) {
  const qc = useQueryClient();
  return useMutation<Supplier, ApiError, SupplierPatch>({
    mutationFn: (body) =>
      call(
        api.PATCH("/api/v1/suppliers/{supplier_id}", {
          params: { path: { supplier_id: id } },
          body,
        }),
      ),
    onSuccess: (s) => {
      qc.setQueryData([...procurementKey, "supplier", id], s);
      void qc.invalidateQueries({ queryKey: procurementKey });
    },
  });
}

export function useSupplierItems(supplierId: string | null | undefined, after?: string) {
  return useQuery<SupplierItemPage, ApiError>({
    queryKey: [...procurementKey, "supplier-items", supplierId, after],
    queryFn: () =>
      call(
        api.GET("/api/v1/suppliers/{supplier_id}/items", {
          params: { path: { supplier_id: supplierId as string }, query: { limit: 200, after } },
        }),
      ),
    enabled: !!supplierId,
  });
}

/** Every item of a supplier, page after page: an order can be for any of them. */
export function useAllSupplierItems(supplierId: string | null | undefined) {
  return useQuery<SupplierItem[], ApiError>({
    queryKey: [...procurementKey, "supplier-items", supplierId, "all"],
    queryFn: async () => {
      const items: SupplierItem[] = [];
      let after: string | undefined;
      do {
        const page: SupplierItemPage = await call(
          api.GET("/api/v1/suppliers/{supplier_id}/items", {
            params: { path: { supplier_id: supplierId as string }, query: { limit: 200, after } },
          }),
        );
        items.push(...page.items);
        after = page.next_cursor ?? undefined;
      } while (after);
      return items;
    },
    enabled: !!supplierId,
  });
}

/** Who sells what is typed, among every supplier that can be ordered from. */
export function useSupplierOffers(text: string, enabled: boolean) {
  const q = text.trim();
  return useQuery<SupplierOffer[], ApiError>({
    queryKey: [...procurementKey, "supplier-offers", q],
    queryFn: async () =>
      (await call(api.GET("/api/v1/supplier-items", { params: { query: { q } } }))).items,
    enabled: enabled && q.length <= 100 && searchable(q),
  });
}

export function useAddSupplierItem(supplierId: string) {
  const qc = useQueryClient();
  return useMutation<SupplierItem, ApiError, { body: SupplierItemBody; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/suppliers/{supplier_id}/items", {
          params: { path: { supplier_id: supplierId }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: procurementKey }),
  });
}

export function useUpdateSupplierItem(supplierId: string) {
  const qc = useQueryClient();
  return useMutation<SupplierItem, ApiError, { itemId: string; body: SupplierItemPatch }>({
    mutationFn: ({ itemId, body }) =>
      call(
        api.PATCH("/api/v1/suppliers/{supplier_id}/items/{item_id}", {
          params: { path: { supplier_id: supplierId, item_id: itemId } },
          body,
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: procurementKey }),
  });
}

// ---------------------------------------------------------------- purchase orders

export interface OrderFilter {
  q?: string;
  status?: OrderStatus;
  supplier_id?: string;
  branch_id?: string;
  after?: string;
  limit?: number;
}

/** The API matches an order by its bare number; people type it as shown, "PO-00023". */
export function orderSearch(q: string | undefined): string | undefined {
  const m = q?.trim().match(/^PO-?0*(\d+)$/i);
  return m ? m[1] : q;
}

export function useOrders(filter: OrderFilter, enabled = true) {
  return useQuery<OrderPage, ApiError>({
    queryKey: [...procurementKey, "orders", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/purchase-orders", {
          params: { query: { limit: PAGE, ...filter, q: orderSearch(filter.q) } },
        }),
      ),
    placeholderData: keepPreviousData,
    enabled,
  });
}

export function useOrder(id: string | null | undefined) {
  return useQuery<Order, ApiError>({
    queryKey: [...procurementKey, "order", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/purchase-orders/{order_id}", {
          params: { path: { order_id: id as string } },
        }),
      ),
    enabled: !!id,
  });
}

/** An approved order as the supplier's document (approved onward only). */
export function useOrderDocument(id: string | null | undefined, enabled = true) {
  return useQuery<OrderDocument, ApiError>({
    queryKey: [...procurementKey, "order-document", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/purchase-orders/{order_id}/document", {
          params: { path: { order_id: id as string } },
        }),
      ),
    enabled: !!id && enabled,
  });
}

/** Saves the order's PDF as the server names it (`PO-00012.pdf`); resolves to the name. */
export function useDownloadOrderPdf() {
  return useMutation<string, ApiError, { id: string; number: number }>({
    mutationFn: async ({ id, number }) => {
      let name = `${orderNumber(number)}.pdf`;
      const blob = await call<Blob>(
        api
          .GET("/api/v1/purchase-orders/{order_id}/pdf", {
            params: { path: { order_id: id } },
            parseAs: "blob",
          })
          .then((r) => {
            name = fileNameOf(r.response, name);
            return r as unknown as { data?: Blob; error?: unknown; response: Response };
          }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}

/** Recipients WhatsApp can open a chat with. */
export function whatsappRecipients(doc: OrderDocument | undefined): OrderRecipient[] {
  return (doc?.recipients ?? []).filter((r) => !!r.whatsapp_link);
}

export function useCreateOrder() {
  const qc = useQueryClient();
  return useMutation<Order, ApiError, { body: OrderBody; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/purchase-orders", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: procurementKey }),
  });
}

export function useUpdateOrder(id: string) {
  const qc = useQueryClient();
  return useMutation<Order, ApiError, OrderPatch>({
    mutationFn: (body) =>
      call(
        api.PATCH("/api/v1/purchase-orders/{order_id}", {
          params: { path: { order_id: id } },
          body,
        }),
      ),
    onSuccess: (o) => {
      qc.setQueryData([...procurementKey, "order", id], o);
      void qc.invalidateQueries({ queryKey: procurementKey });
    },
  });
}

export function useOrderStep(id: string) {
  const qc = useQueryClient();
  return useMutation<Order, ApiError, { step: OrderStep; body: StepBody; key: string }>({
    mutationFn: ({ step, body, key }) =>
      call(
        api.POST("/api/v1/purchase-orders/{order_id}/{step}", {
          params: { path: { order_id: id, step }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: (o) => {
      qc.setQueryData([...procurementKey, "order", id], o);
      void qc.invalidateQueries({ queryKey: procurementKey });
    },
  });
}

// ---------------------------------------------------------------- order emails

/** The email Medina proposes for an approved order (To, subject, message, the PDF). */
export function useEmailDraft(id: string | null | undefined) {
  return useQuery<OrderEmailDraft, ApiError>({
    queryKey: [...procurementKey, "email-draft", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/purchase-orders/{order_id}/email-draft", {
          params: { path: { order_id: id as string } },
        }),
      ),
    enabled: !!id,
    // The form is filled once from the draft; a refetch must not overwrite edits.
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
}

/** Sends the order to the supplier with its PDF attached. One key per send intent. */
export function useSendOrderEmail(id: string) {
  const qc = useQueryClient();
  return useMutation<OrderEmail, ApiError, { body: SendOrderEmailBody; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/purchase-orders/{order_id}/emails", {
          params: { path: { order_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    // A failure is recorded too, so the log changes either way.
    onSettled: () => qc.invalidateQueries({ queryKey: [...procurementKey, "emails", id] }),
  });
}

/** The order's emails, newest first. */
export function useOrderEmails(id: string | null | undefined, enabled = true) {
  return useQuery<OrderEmail[], ApiError>({
    queryKey: [...procurementKey, "emails", id],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/purchase-orders/{order_id}/emails", {
            params: { path: { order_id: id as string } },
          }),
        )
      ).items,
    enabled: !!id && enabled,
  });
}

// ---------------------------------------------------------------- goods receipts

export interface ReceiptFilter {
  purchase_order_id?: string;
  status?: Receipt["status"];
  branch_id?: string;
  awaiting_release?: boolean;
  after?: string;
  limit?: number;
}

export function useReceipts(filter: ReceiptFilter, enabled = true) {
  return useQuery<ReceiptPage, ApiError>({
    queryKey: [...procurementKey, "receipts", filter],
    queryFn: () =>
      call(api.GET("/api/v1/goods-receipts", { params: { query: { limit: PAGE, ...filter } } })),
    placeholderData: keepPreviousData,
    enabled,
  });
}

export function useReceipt(id: string | null | undefined) {
  return useQuery<Receipt, ApiError>({
    queryKey: [...procurementKey, "receipt", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/goods-receipts/{receipt_id}", {
          params: { path: { receipt_id: id as string } },
        }),
      ),
    enabled: !!id,
  });
}

export function useCreateReceipt() {
  const qc = useQueryClient();
  return useMutation<Receipt, ApiError, { body: ReceiptBody; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/goods-receipts", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: (r) => {
      qc.setQueryData([...procurementKey, "receipt", r.id], r);
      void qc.invalidateQueries({ queryKey: procurementKey });
    },
  });
}

export function useUpdateReceipt() {
  const qc = useQueryClient();
  return useMutation<Receipt, ApiError, { id: string; body: ReceiptPatch }>({
    mutationFn: ({ id, body }) =>
      call(
        api.PATCH("/api/v1/goods-receipts/{receipt_id}", {
          params: { path: { receipt_id: id } },
          body,
        }),
      ),
    onSuccess: (r) => {
      qc.setQueryData([...procurementKey, "receipt", r.id], r);
      void qc.invalidateQueries({ queryKey: procurementKey });
    },
  });
}

export function usePostReceipt() {
  const qc = useQueryClient();
  return useMutation<Receipt, ApiError, { id: string; key: string }>({
    mutationFn: ({ id, key }) =>
      call(
        api.POST("/api/v1/goods-receipts/{receipt_id}/post", {
          params: { path: { receipt_id: id }, header: { "Idempotency-Key": key } },
          body: {},
        }),
      ),
    onSuccess: (r) => {
      qc.setQueryData([...procurementKey, "receipt", r.id], r);
      void qc.invalidateQueries({ queryKey: procurementKey });
    },
  });
}

export function useDecisions(receiptId: string | null | undefined) {
  return useQuery<Decision[], ApiError>({
    queryKey: [...procurementKey, "decisions", receiptId],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/goods-receipts/{receipt_id}/decisions", {
            params: { path: { receipt_id: receiptId as string } },
          }),
        )
      ).items,
    enabled: !!receiptId,
  });
}

export function useDecide(receiptId: string) {
  const qc = useQueryClient();
  return useMutation<Decision, ApiError, { lineNo: number; body: DecisionBody; key: string }>({
    mutationFn: ({ lineNo, body, key }) =>
      call(
        api.POST("/api/v1/goods-receipts/{receipt_id}/lines/{line_no}/decisions", {
          params: {
            path: { receipt_id: receiptId, line_no: lineNo },
            header: { "Idempotency-Key": key },
          },
          body,
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: procurementKey }),
  });
}

// ---------------------------------------------------------------- branches

export function useLocations(branchId: string | null | undefined) {
  return useQuery<Location[], ApiError>({
    queryKey: [...procurementKey, "locations", branchId],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/locations", {
          params: { path: { branch_id: branchId as string } },
        }),
      ),
    enabled: !!branchId,
    staleTime: 60_000,
  });
}
