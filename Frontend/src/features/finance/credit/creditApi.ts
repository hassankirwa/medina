//! Credit control calls (plan `finance` phase 8; designs F10b, F11, F12): the credit profile,
//! the collections worklist with assignment, promises and notes, collection calls through
//! Telesales (`purpose` collections), and write-offs with their evidence. One Idempotency-Key
//! per intent; a stale version answers 409.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { tasksKey } from "../../tasks/api";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { customersKey } from "../../customers/api";
import { saveFile } from "../../products/pricingApi";
import { telesalesKey } from "../../telesales/api";
import { financeKey, receivablesKey } from "../api";
import { invoicesKey } from "../invoices/invoicesApi";
import type {
  CollectionNote,
  CreditProfile,
  OverdueBand,
  PaymentPromise,
  WriteOff,
  WriteOffStatus,
  WriteOffStep,
} from "./creditControl";

const collectionsKey = [...financeKey, "collections"] as const;
const writeOffsKey = [...financeKey, "write-offs"] as const;
const header = (key: string) => ({ header: { "Idempotency-Key": key } });

// ------------------------------------------------------------------- credit profile

export function useCreditProfile(customerId: string, enabled = true) {
  return useQuery<CreditProfile, ApiError>({
    queryKey: [...receivablesKey, "credit-profile", customerId],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/receivables/customers/{customer_id}/credit-profile", {
          params: { path: { customer_id: customerId } },
        }),
      ),
    enabled: enabled && !!customerId,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** After a status change: the profile's history and the worklist move with it. */
export function useCreditChanged() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: receivablesKey });
    void qc.invalidateQueries({ queryKey: collectionsKey });
    void qc.invalidateQueries({ queryKey: customersKey });
  };
}

// ------------------------------------------------------------------- collections

export interface WorklistFilter {
  assignee_id?: string;
  branch_id?: string;
  broken_only?: boolean;
  band?: OverdueBand;
}

/** People a customer's collections may be assigned to (holders of finance.collections). */
export function useCollectors(enabled = true) {
  return useQuery<Schemas["CollectorList"], ApiError>({
    queryKey: [...collectionsKey, "collectors"],
    queryFn: () => call(api.GET("/api/v1/finance/collectors")),
    enabled,
    staleTime: 5 * 60_000,
  });
}

export function useWorklist(filter: WorklistFilter, enabled = true) {
  return useQuery<Schemas["WorklistPageDto"], ApiError>({
    queryKey: [...collectionsKey, "worklist", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/collections", {
          params: {
            query: {
              ...(filter.assignee_id ? { assignee_id: filter.assignee_id } : {}),
              ...(filter.branch_id ? { branch_id: filter.branch_id } : {}),
              ...(filter.broken_only ? { broken_only: true } : {}),
              ...(filter.band ? { band: filter.band } : {}),
              limit: 200,
            },
          },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
  });
}

function useCollectionsChanged() {
  const qc = useQueryClient();
  return () => void qc.invalidateQueries({ queryKey: collectionsKey });
}

/** Assigns a customer's collections to a collector, or to nobody (idempotent PUT). */
export function useAssignCollections() {
  const changed = useCollectionsChanged();
  return useMutation<unknown, ApiError, { customerId: string; assigneeId: string | null }>({
    mutationFn: ({ customerId, assigneeId }) =>
      call(
        api.PUT("/api/v1/finance/collections/customers/{customer_id}/assignee", {
          params: { path: { customer_id: customerId } },
          body: { assignee_id: assigneeId },
        }),
      ),
    onSuccess: changed,
  });
}

export function usePromises(customerId: string, enabled = true) {
  return useQuery<PaymentPromise[], ApiError>({
    queryKey: [...collectionsKey, "promises", customerId],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/finance/collections/customers/{customer_id}/promises", {
            params: { path: { customer_id: customerId } },
          }),
        )
      ).items,
    enabled: enabled && !!customerId,
  });
}

export function useRecordPromise(customerId: string) {
  const changed = useCollectionsChanged();
  const qc = useQueryClient();
  return useMutation<PaymentPromise, ApiError, { body: Schemas["PromiseRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/finance/collections/customers/{customer_id}/promises", {
          params: { path: { customer_id: customerId }, ...header(key) },
          body,
        }),
      ),
    onSuccess: () => {
      changed();
      void qc.invalidateQueries({ queryKey: receivablesKey });
    },
  });
}

export function useCollectionNotes(customerId: string, enabled = true) {
  return useQuery<CollectionNote[], ApiError>({
    queryKey: [...collectionsKey, "notes", customerId],
    queryFn: async () =>
      (
        await call(
          api.GET("/api/v1/finance/collections/customers/{customer_id}/notes", {
            params: { path: { customer_id: customerId } },
          }),
        )
      ).items,
    enabled: enabled && !!customerId,
  });
}

export function useAddNote(customerId: string) {
  const changed = useCollectionsChanged();
  return useMutation<CollectionNote, ApiError, { body: Schemas["NoteRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/finance/collections/customers/{customer_id}/notes", {
          params: { path: { customer_id: customerId }, ...header(key) },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

/**
 * Logs a collection call that has happened: Telesales starts it (`purpose` collections, at the
 * customer's home branch) and ends it with the outcome and notes. A start that went through is
 * kept, so a retry only ends it.
 */
export function useLogCollectionCall() {
  const qc = useQueryClient();
  return useMutation<
    Schemas["CallDto"],
    ApiError,
    {
      started: Schemas["CallDto"] | null;
      onStarted: (c: Schemas["CallDto"]) => void;
      start: Schemas["StartCallRequest"];
      end: Omit<Schemas["EndCallRequest"], "expected_version">;
      startKey: string;
      endKey: string;
    }
  >({
    mutationFn: async ({ started, onStarted, start, end, startKey, endKey }) => {
      let c = started;
      if (!c) {
        c = await call(api.POST("/api/v1/calls", { params: header(startKey), body: start }));
        onStarted(c);
      }
      return call(
        api.POST("/api/v1/calls/{call_id}/end", {
          params: { path: { call_id: c.id }, ...header(endKey) },
          body: { ...end, expected_version: c.version },
        }),
      );
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: telesalesKey });
      void qc.invalidateQueries({ queryKey: collectionsKey });
    },
  });
}

// ------------------------------------------------------------------- write-offs

export interface WriteOffFilter {
  status?: WriteOffStatus;
  customer_id?: string;
}

export function useWriteOffs(filter: WriteOffFilter, enabled = true) {
  return useQuery<Schemas["WriteOffPage"], ApiError>({
    queryKey: [...writeOffsKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/write-offs", {
          params: {
            query: {
              ...(filter.status ? { status: filter.status } : {}),
              ...(filter.customer_id ? { customer_id: filter.customer_id } : {}),
              limit: 100,
            },
          },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export function useWriteOff(id: string) {
  return useQuery<WriteOff, ApiError>({
    queryKey: [...writeOffsKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/write-offs/{write_off_id}", {
          params: { path: { write_off_id: id } },
        }),
      ),
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

function useWriteOffChanged() {
  const qc = useQueryClient();
  return (w: WriteOff) => {
    qc.setQueryData([...writeOffsKey, "one", w.id], w);
    void qc.invalidateQueries({ queryKey: [...writeOffsKey, "list"] });
    void qc.invalidateQueries({ queryKey: receivablesKey });
    void qc.invalidateQueries({ queryKey: collectionsKey });
    // A posted or reversed write-off changes the customer's credit strip and the invoices'
    // balance due and status.
    void qc.invalidateQueries({ queryKey: customersKey });
    void qc.invalidateQueries({ queryKey: invoicesKey });
  };
}

export function useCreateWriteOff() {
  const changed = useWriteOffChanged();
  return useMutation<WriteOff, ApiError, { body: Schemas["CreateWriteOffRequest"]; key: string }>({
    mutationFn: ({ body, key }) =>
      call(api.POST("/api/v1/finance/write-offs", { params: header(key), body })),
    onSuccess: changed,
  });
}

export function useUploadEvidence() {
  const changed = useWriteOffChanged();
  return useMutation<WriteOff, ApiError, { id: string; file: File }>({
    mutationFn: ({ id, file }) =>
      call(
        api.POST("/api/v1/finance/write-offs/{write_off_id}/evidence", {
          params: { path: { write_off_id: id }, query: { file_name: file.name } },
          // The body is the file's bytes, sent as is.
          body: file as unknown as number[],
          bodySerializer: (b: unknown) => b as BodyInit,
          headers: { "Content-Type": file.type || "application/octet-stream" },
        }),
      ),
    onSuccess: changed,
  });
}

export function useDownloadEvidence(writeOffId: string) {
  return useMutation<string, ApiError, Schemas["WriteOffEvidenceDto"]>({
    mutationFn: async (ev) => {
      const blob = await call<Blob>(
        api
          .GET("/api/v1/finance/write-offs/{write_off_id}/evidence/{evidence_id}", {
            params: { path: { write_off_id: writeOffId, evidence_id: ev.id } },
            parseAs: "blob",
          })
          .then((r) => r as unknown as { data?: Blob; error?: unknown; response: Response }),
      );
      saveFile(blob, ev.file_name);
      return ev.file_name;
    },
  });
}

export function useStepWriteOff() {
  const changed = useWriteOffChanged();
  return useMutation<
    WriteOff,
    ApiError,
    { id: string; step: WriteOffStep; expected_version: number; comment?: string; key: string }
  >({
    mutationFn: ({ id, step, expected_version, comment, key }) =>
      call(
        api.POST("/api/v1/finance/write-offs/{write_off_id}/{step}", {
          params: { path: { write_off_id: id, step }, ...header(key) },
          body: { expected_version, comment: comment?.trim() || null },
        }),
      ),
    onSuccess: changed,
  });
}

/**
 * "Also block the customer" after a write-off is approved: the Customers status command, as the
 * director, on the customer's current version. Customers stay the only writer of the status.
 */
export function useBlockCustomer() {
  const qc = useQueryClient();
  return useMutation<Schemas["CustomerDto"], ApiError, { customerId: string; reason: string }>({
    mutationFn: async ({ customerId, reason }) => {
      const c = await call(
        api.GET("/api/v1/customers/{customer_id}", {
          params: { path: { customer_id: customerId } },
        }),
      );
      return call(
        api.POST("/api/v1/customers/{customer_id}/status", {
          params: { path: { customer_id: customerId } },
          body: { status: "blocked", reason, expected_version: c.version },
        }),
      );
    },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: customersKey });
      void qc.invalidateQueries({ queryKey: receivablesKey });
    },
  });
}

// ------------------------------------------------------------------- VAT relief (G4)

export type VatRelief = Schemas["VatReliefDto"];
export type VatReliefStep = Schemas["VatReliefStepDto"];

function useReliefChanged(writeOffId: string) {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: [...writeOffsKey, "one", writeOffId] });
    void qc.invalidateQueries({ queryKey: [...writeOffsKey, "list"] });
    void qc.invalidateQueries({ queryKey: financeKey });
    // The director's queue and badge: a claim waiting, approved or rejected.
    void qc.invalidateQueries({ queryKey: tasksKey });
  };
}

/** Asks for VAT bad-debt relief on a posted write-off. */
export function useRequestRelief(writeOffId: string) {
  const changed = useReliefChanged(writeOffId);
  return useMutation<
    VatRelief,
    ApiError,
    { ground: Schemas["ReliefGroundDto"]; note: string; key: string }
  >({
    mutationFn: ({ ground, note, key }) =>
      call(
        api.POST("/api/v1/finance/write-offs/{write_off_id}/vat-relief", {
          params: { path: { write_off_id: writeOffId }, ...header(key) },
          body: { ground, note: note.trim() || null },
        }),
      ),
    onSuccess: changed,
  });
}

/** Approve, reject, withdraw, or KRA's answer (refunded, refused). */
export function useStepRelief(writeOffId: string) {
  const changed = useReliefChanged(writeOffId);
  return useMutation<
    VatRelief,
    ApiError,
    {
      id: string;
      step: VatReliefStep;
      expected_version: number;
      comment?: string;
      date?: string;
      journal_id?: string;
      key: string;
    }
  >({
    mutationFn: ({ id, step, expected_version, comment, date, journal_id, key }) =>
      call(
        api.POST("/api/v1/finance/vat-relief/{claim_id}/{step}", {
          params: { path: { claim_id: id, step }, ...header(key) },
          body: {
            expected_version,
            comment: comment?.trim() || null,
            date: date || null,
            journal_id: journal_id || null,
          },
        }),
      ),
    onSuccess: changed,
  });
}
