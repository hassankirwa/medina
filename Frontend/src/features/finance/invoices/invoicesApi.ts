//! Sales invoice and credit note calls (plan `finance` phase 7; designs F1–F4). Every write
//! carries an Idempotency-Key; issuing, cancelling and credit note steps carry the version last
//! read.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { fileNameOf, saveFile } from "../../products/pricingApi";
import { tasksKey } from "../../tasks/api";
import { financeKey, receivablesKey } from "../api";
import type {
  BulkIssueResult,
  CreditNote,
  CreditNoteStatus,
  CreditNoteStep,
  CreditReason,
  Invoice,
  InvoiceStatus,
  InvoiceSummary,
  ReadyDelivery,
} from "./invoices";
import { issueInRuns } from "./invoices";

export const invoicesKey = [...financeKey, "invoices"] as const;
export const creditNotesKey = [...financeKey, "credit-notes"] as const;

export interface InvoiceFilter {
  status?: InvoiceStatus;
  customer_id?: string;
  site_id?: string;
  from?: string;
  to?: string;
  q?: string;
  after?: string;
  limit?: number;
}

export function useInvoices(filter: InvoiceFilter, enabled = true) {
  return useQuery<{ items: InvoiceSummary[]; next_cursor?: string | null }, ApiError>({
    queryKey: [...invoicesKey, "list", filter],
    queryFn: () => call(api.GET("/api/v1/finance/invoices", { params: { query: filter } })),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export interface ReadyFilter {
  site_id?: string;
  customer_id?: string;
  from?: string;
  to?: string;
}

export function useReadyToInvoice(filter: ReadyFilter, enabled = true) {
  return useQuery<ReadyDelivery[], ApiError>({
    queryKey: [...invoicesKey, "ready", filter],
    queryFn: () =>
      call(api.GET("/api/v1/finance/invoices/ready-to-invoice", { params: { query: filter } })),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export function useInvoice(id: string | undefined) {
  return useQuery<Invoice, ApiError>({
    queryKey: [...invoicesKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/invoices/{invoice_id}", {
          params: { path: { invoice_id: id as string } },
        }),
      ),
    enabled: !!id,
  });
}

function useInvoicesChanged() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: invoicesKey });
    void qc.invalidateQueries({ queryKey: receivablesKey });
    void qc.invalidateQueries({ queryKey: [...financeKey, "entries"] });
    void qc.invalidateQueries({ queryKey: tasksKey });
  };
}

/** Drafts an invoice for every delivery not yet invoiced; answers the drafts made. */
export function useGenerateInvoices() {
  const changed = useInvoicesChanged();
  return useMutation<string[], ApiError, { key: string }>({
    mutationFn: async ({ key }) =>
      (
        await call(
          api.POST("/api/v1/finance/invoices/generate", {
            params: { header: { "Idempotency-Key": key } },
            body: {},
          }),
        )
      ).invoice_ids,
    onSuccess: changed,
  });
}

/** Issues drafts, each on its own: one refusal never stops the others. */
export function useBulkIssue() {
  const changed = useInvoicesChanged();
  return useMutation<
    BulkIssueResult[],
    ApiError,
    { invoices: Array<{ id: string; expected_version: number }>; key: string }
  >({
    // The API takes 100 at a time: larger selections go in runs, results merged in order.
    mutationFn: ({ invoices, key }) =>
      issueInRuns(
        invoices,
        key,
        async (run, runKey) =>
          (
            await call(
              api.POST("/api/v1/finance/invoices/issue", {
                params: { header: { "Idempotency-Key": runKey } },
                body: { invoices: run },
              }),
            )
          ).results,
      ),
    onSuccess: changed,
  });
}

export function useIssueInvoice() {
  const changed = useInvoicesChanged();
  return useMutation<Invoice, ApiError, { id: string; expected_version: number; key: string }>({
    mutationFn: ({ id, expected_version, key }) =>
      call(
        api.POST("/api/v1/finance/invoices/{invoice_id}/issue", {
          params: { path: { invoice_id: id }, header: { "Idempotency-Key": key } },
          body: { expected_version },
        }),
      ),
    onSuccess: changed,
  });
}

export function useCancelInvoice() {
  const changed = useInvoicesChanged();
  return useMutation<
    Invoice,
    ApiError,
    { id: string; expected_version: number; reason: string; key: string }
  >({
    mutationFn: ({ id, expected_version, reason, key }) =>
      call(
        api.POST("/api/v1/finance/invoices/{invoice_id}/cancel", {
          params: { path: { invoice_id: id }, header: { "Idempotency-Key": key } },
          body: { expected_version, reason },
        }),
      ),
    onSuccess: changed,
  });
}

/** The invoice as a PDF in the customer's style (branded or plain). */
export function useDownloadInvoicePdf() {
  return useMutation<string, ApiError, { id: string; code?: string | null }>({
    mutationFn: async ({ id, code }) => {
      let name = `${code ?? "draft-invoice"}.pdf`;
      const blob = await call<Blob>(
        api
          .GET("/api/v1/finance/invoices/{invoice_id}/pdf", {
            params: { path: { invoice_id: id } },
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

// ---------- credit notes (step 7.8, design F4) ----------

export interface CreditFilter {
  status?: CreditNoteStatus;
  customer_id?: string;
  invoice_id?: string;
  after?: string;
}

export function useCreditNotes(filter: CreditFilter, enabled = true) {
  return useQuery<{ items: CreditNote[]; next_cursor?: string | null }, ApiError>({
    queryKey: [...creditNotesKey, "list", filter],
    queryFn: () => call(api.GET("/api/v1/finance/credit-notes", { params: { query: filter } })),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export function useCreditNote(id: string) {
  return useQuery<CreditNote, ApiError>({
    queryKey: [...creditNotesKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/credit-notes/{credit_note_id}", {
          params: { path: { credit_note_id: id } },
        }),
      ),
  });
}

export type CreditLine = Schemas["CreditNoteLineRequest"];

function useCreditChanged() {
  const qc = useQueryClient();
  const invoices = useInvoicesChanged();
  return () => {
    void qc.invalidateQueries({ queryKey: creditNotesKey });
    invoices();
  };
}

export function useCreateCreditNote() {
  const changed = useCreditChanged();
  return useMutation<
    CreditNote,
    ApiError,
    { invoice_id: string; reason: CreditReason; note: string; lines: CreditLine[]; key: string }
  >({
    mutationFn: ({ key, ...body }) =>
      call(
        api.POST("/api/v1/finance/credit-notes", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export function useUpdateCreditNote() {
  const changed = useCreditChanged();
  return useMutation<
    CreditNote,
    ApiError,
    {
      id: string;
      expected_version: number;
      reason: CreditReason;
      note: string;
      lines: CreditLine[];
    }
  >({
    mutationFn: ({ id, ...body }) =>
      call(
        api.PATCH("/api/v1/finance/credit-notes/{credit_note_id}", {
          params: { path: { credit_note_id: id } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export function useCreditNoteStep() {
  const changed = useCreditChanged();
  return useMutation<
    CreditNote,
    ApiError,
    {
      id: string;
      step: CreditNoteStep;
      expected_version: number;
      comment?: string | null;
      key: string;
    }
  >({
    mutationFn: ({ id, step, expected_version, comment, key }) =>
      call(
        api.POST("/api/v1/finance/credit-notes/{credit_note_id}/{step}", {
          params: { path: { credit_note_id: id, step }, header: { "Idempotency-Key": key } },
          body: { expected_version, comment: comment || null },
        }),
      ),
    onSuccess: changed,
  });
}
