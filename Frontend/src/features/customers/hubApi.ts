//! Customer hub calls (plan `customer-hub` H1): the page's summary (header and tab counts),
//! contacts one at a time with the customer's `expected_version`, and documents (upload as
//! the file's bytes, list, download, remove).

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { fileNameOf, saveFile } from "../products/pricingApi";
import { customersKey, type Customer } from "./api";

export type CustomerHubSummary = Schemas["CustomerHubSummaryDto"];
export type LicenceStatus = Schemas["LicenceStatusDto"];
export type ContactChange = Schemas["ContactChangeRequest"];
export type CustomerDocument = Schemas["CustomerDocumentDto"];
export type DocumentKind = Schemas["DocumentKindDto"];

const summaryKey = (id: string) => [...customersKey, "summary", id] as const;
const documentsKey = (id: string) => [...customersKey, "documents", id] as const;

export function useCustomerSummary(id: string) {
  return useQuery<CustomerHubSummary, ApiError>({
    queryKey: summaryKey(id),
    queryFn: () =>
      call(
        api.GET("/api/v1/customers/{customer_id}/summary", {
          params: { path: { customer_id: id } },
        }),
      ),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** After a customer changed: the record, its summary, the list and the history. */
function useSaved() {
  const qc = useQueryClient();
  return (c: Customer) => {
    qc.setQueryData([...customersKey, "one", c.id], c);
    void qc.invalidateQueries({ queryKey: summaryKey(c.id) });
    void qc.invalidateQueries({ queryKey: [...customersKey, "list"] });
    void qc.invalidateQueries({ queryKey: [...customersKey, "history", c.id] });
  };
}

export function useAddContact(customerId: string) {
  const saved = useSaved();
  return useMutation<Customer, ApiError, ContactChange>({
    mutationFn: (body) =>
      call(
        api.POST("/api/v1/customers/{customer_id}/contacts", {
          params: { path: { customer_id: customerId } },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useUpdateContact(customerId: string) {
  const saved = useSaved();
  return useMutation<Customer, ApiError, { contactId: string; body: ContactChange }>({
    mutationFn: ({ contactId, body }) =>
      call(
        api.PUT("/api/v1/customers/{customer_id}/contacts/{contact_id}", {
          params: { path: { customer_id: customerId, contact_id: contactId } },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useRemoveContact(customerId: string) {
  const saved = useSaved();
  return useMutation<Customer, ApiError, { contactId: string; expectedVersion: number }>({
    mutationFn: ({ contactId, expectedVersion }) =>
      call(
        api.DELETE("/api/v1/customers/{customer_id}/contacts/{contact_id}", {
          params: {
            path: { customer_id: customerId, contact_id: contactId },
            query: { expected_version: expectedVersion },
          },
        }),
      ),
    onSuccess: saved,
  });
}

export function useCustomerDocuments(customerId: string) {
  return useQuery<Schemas["CustomerDocumentList"], ApiError>({
    queryKey: documentsKey(customerId),
    queryFn: () =>
      call(
        api.GET("/api/v1/customers/{customer_id}/documents", {
          params: { path: { customer_id: customerId } },
        }),
      ),
  });
}

function useDocumentsChanged(customerId: string) {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: documentsKey(customerId) });
    void qc.invalidateQueries({ queryKey: summaryKey(customerId) });
    void qc.invalidateQueries({ queryKey: [...customersKey, "history", customerId] });
  };
}

export function useUploadDocument(customerId: string) {
  const changed = useDocumentsChanged(customerId);
  return useMutation<CustomerDocument, ApiError, { file: File; kind: DocumentKind; note?: string }>(
    {
      mutationFn: ({ file, kind, note }) =>
        call(
          api.POST("/api/v1/customers/{customer_id}/documents", {
            params: {
              path: { customer_id: customerId },
              query: { kind, file_name: file.name, ...(note?.trim() ? { note: note.trim() } : {}) },
            },
            // The body is the file's bytes, sent as is.
            body: file as unknown as number[],
            bodySerializer: (b: unknown) => b as BodyInit,
            headers: { "Content-Type": "application/octet-stream" },
          }),
        ),
      onSuccess: changed,
    },
  );
}

export function useRemoveDocument(customerId: string) {
  const changed = useDocumentsChanged(customerId);
  return useMutation<unknown, ApiError, string>({
    mutationFn: (documentId) =>
      call(
        api.DELETE("/api/v1/customers/{customer_id}/documents/{document_id}", {
          params: { path: { customer_id: customerId, document_id: documentId } },
        }),
      ),
    onSuccess: changed,
  });
}

/** Downloads a document's file; the browser saves it under its name. */
export function useDownloadDocument(customerId: string) {
  return useMutation<string, ApiError, CustomerDocument>({
    mutationFn: async (d) => {
      let name = d.file_name;
      const blob = await call<Blob>(
        api
          .GET("/api/v1/customers/{customer_id}/documents/{document_id}/content", {
            params: { path: { customer_id: customerId, document_id: d.id } },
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
