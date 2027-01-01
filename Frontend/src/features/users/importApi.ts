//! Employee list import calls (plan `four_imports_plan`, section 5): check a file (its bytes,
//! sent as is), apply a checked run (one Idempotency-Key per intent), the runs so far and the
//! blank template. A check stores the run; nothing is invited until it is applied.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { fileNameOf, saveFile } from "../products/pricingApi";

export type EmployeeImport = Schemas["EmployeeImportDto"];
export type EmployeeImportRow = Schemas["EmployeeImportRowDto"];

const importsKey = ["users", "imports"] as const;

export function useEmployeeImports(enabled: boolean) {
  return useQuery<Schemas["EmployeeImportPage"], ApiError>({
    queryKey: [...importsKey, "list"],
    queryFn: () => call(api.GET("/api/v1/employee-imports", { params: { query: { limit: 50 } } })),
    enabled,
  });
}

export function useEmployeeImport(id: string | undefined) {
  return useQuery<EmployeeImport, ApiError>({
    queryKey: [...importsKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/employee-imports/{import_id}", {
          params: { path: { import_id: id ?? "" } },
        }),
      ),
    enabled: !!id,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** Reads and checks a file; the answer is the stored run. */
export function useCheckEmployeeImport() {
  const qc = useQueryClient();
  return useMutation<EmployeeImport, ApiError, File>({
    mutationFn: (file) =>
      call(
        api.POST("/api/v1/employee-imports", {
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

export function useApplyEmployeeImport() {
  const qc = useQueryClient();
  return useMutation<EmployeeImport, ApiError, { id: string; confirm: number[]; key: string }>({
    mutationFn: ({ id, confirm, key }) =>
      call(
        api.POST("/api/v1/employee-imports/{import_id}/apply", {
          params: { path: { import_id: id }, header: { "Idempotency-Key": key } },
          body: { confirm_rows: confirm },
        }),
      ),
    onSuccess: (run) => {
      qc.setQueryData([...importsKey, "one", run.id], run);
      void qc.invalidateQueries({ queryKey: importsKey });
    },
  });
}

export function useDownloadEmployeeTemplate() {
  return useMutation<string, ApiError, void>({
    mutationFn: async () => {
      let name = "employee-import-template.csv";
      const blob = await call<Blob>(
        api.GET("/api/v1/employee-imports/template", { parseAs: "blob" }).then((r) => {
          name = fileNameOf(r.response, name);
          return r as unknown as { data?: Blob; error?: unknown; response: Response };
        }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}
