//! Supplier list import calls (plan `four_imports_plan`, section 4): check a file (its bytes,
//! sent as is), apply a checked run (one Idempotency-Key per intent), the runs so far and the
//! blank template. A check stores the run; nothing becomes a supplier until it is applied.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { fileNameOf, saveFile } from "../products/pricingApi";
import { procurementKey } from "./api";

export type SupplierImport = Schemas["SupplierImportDto"];
export type SupplierImportRow = Schemas["SupplierImportRowDto"];

const importsKey = [...procurementKey, "imports"] as const;

export function useSupplierImports(enabled: boolean) {
  return useQuery<Schemas["SupplierImportPage"], ApiError>({
    queryKey: [...importsKey, "list"],
    queryFn: () => call(api.GET("/api/v1/supplier-imports", { params: { query: { limit: 50 } } })),
    enabled,
  });
}

export function useSupplierImport(id: string | undefined) {
  return useQuery<SupplierImport, ApiError>({
    queryKey: [...importsKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/supplier-imports/{import_id}", {
          params: { path: { import_id: id ?? "" } },
        }),
      ),
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** Reads and checks a file; the answer is the stored run. */
export function useCheckSupplierImport() {
  const qc = useQueryClient();
  return useMutation<SupplierImport, ApiError, File>({
    mutationFn: (file) =>
      call(
        api.POST("/api/v1/supplier-imports", {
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

export function useApplySupplierImport() {
  const qc = useQueryClient();
  return useMutation<SupplierImport, ApiError, { id: string; confirm: number[]; key: string }>({
    mutationFn: ({ id, confirm, key }) =>
      call(
        api.POST("/api/v1/supplier-imports/{import_id}/apply", {
          params: { path: { import_id: id }, header: { "Idempotency-Key": key } },
          body: { confirm_rows: confirm },
        }),
      ),
    onSuccess: (run) => {
      qc.setQueryData([...importsKey, "one", run.id], run);
      void qc.invalidateQueries({ queryKey: procurementKey });
    },
  });
}

export function useDownloadSupplierTemplate() {
  return useMutation<string, ApiError, void>({
    mutationFn: async () => {
      let name = "supplier-import-template.csv";
      const blob = await call<Blob>(
        api.GET("/api/v1/supplier-imports/template", { parseAs: "blob" }).then((r) => {
          name = fileNameOf(r.response, name);
          return r as unknown as { data?: Blob; error?: unknown; response: Response };
        }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}
