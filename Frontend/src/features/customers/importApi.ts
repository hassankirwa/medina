//! Customer list import calls (plan `sales-customers` phase 1b): check a file (its bytes,
//! sent as is), apply a checked run (one Idempotency-Key per intent), the runs so far and the
//! blank template. A check stores the run; nothing becomes a customer until it is applied.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { fileNameOf, saveFile } from "../products/pricingApi";
import { customersKey } from "./api";

export type CustomerImport = Schemas["CustomerImportDto"];
export type CustomerImportRow = Schemas["CustomerImportRowDto"];
export type CustomerImportSummary = Schemas["CustomerImportSummaryDto"];
export type CustomerImportRowStatus = Schemas["CustomerImportRowStatusDto"];

const importsKey = [...customersKey, "imports"] as const;

export function useCustomerImports(enabled: boolean) {
  return useQuery<Schemas["CustomerImportPage"], ApiError>({
    queryKey: [...importsKey, "list"],
    queryFn: () => call(api.GET("/api/v1/customer-imports", { params: { query: { limit: 50 } } })),
    enabled,
  });
}

export function useCustomerImport(id: string | undefined) {
  return useQuery<CustomerImport, ApiError>({
    queryKey: [...importsKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/customer-imports/{import_id}", {
          params: { path: { import_id: id ?? "" } },
        }),
      ),
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** Reads and checks a file; the answer is the stored run. */
export function useCheckCustomerImport() {
  const qc = useQueryClient();
  return useMutation<CustomerImport, ApiError, File>({
    mutationFn: (file) =>
      call(
        api.POST("/api/v1/customer-imports", {
          params: { query: { file_name: file.name } },
          // The body is the file's bytes, sent as is.
          body: file as unknown as number[],
          bodySerializer: (b: unknown) => b as BodyInit,
          headers: { "Content-Type": "application/octet-stream" },
        }),
      ),
    onSuccess: (run) => {
      qc.setQueryData([...importsKey, "one", run.id], run);
      void qc.invalidateQueries({ queryKey: [...importsKey, "list"] });
    },
  });
}

export function useApplyCustomerImport() {
  const qc = useQueryClient();
  return useMutation<CustomerImport, ApiError, { id: string; confirm: number[]; key: string }>({
    mutationFn: ({ id, confirm, key }) =>
      call(
        api.POST("/api/v1/customer-imports/{import_id}/apply", {
          params: { path: { import_id: id }, header: { "Idempotency-Key": key } },
          body: { confirm_rows: confirm },
        }),
      ),
    onSuccess: (run) => {
      qc.setQueryData([...importsKey, "one", run.id], run);
      void qc.invalidateQueries({ queryKey: customersKey });
    },
  });
}

export function useDownloadCustomerTemplate() {
  return useMutation<string, ApiError, void>({
    mutationFn: async () => {
      let name = "customer-import-template.csv";
      const blob = await call<Blob>(
        api.GET("/api/v1/customer-imports/template", { parseAs: "blob" }).then((r) => {
          name = fileNameOf(r.response, name);
          return r as unknown as { data?: Blob; error?: unknown; response: Response };
        }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}
