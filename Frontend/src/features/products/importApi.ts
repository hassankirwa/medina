//! Catalogue import calls (backend 2d, ADR 0011): stage a file, map dosage-form
//! wordings (proposed by one person, approved by another), parse, then draft,
//! submit and approve in the background, polling each step until it's done.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { newIdempotencyKey } from "../../lib/idempotency";
import { catalogueKey } from "./api";
import { fileNameOf, saveFile } from "./pricingApi";

export type ImportRun = Schemas["ImportRunDto"];
export type ImportKind = Schemas["ImportKindDto"];
export type ImportRow = Schemas["ImportRowDto"];
export type ImportStep = Schemas["ImportStepDto"];
export type FormMapping = Schemas["FormMappingDto"];
export type FormMappingRequest = Schemas["FormMappingRequest"];

export const importKey = ["imports"] as const;

export function useImportRuns() {
  return useQuery<Schemas["ImportRunPage"], ApiError>({
    queryKey: [...importKey, "runs"],
    queryFn: () => call(api.GET("/api/v1/imports", { params: { query: { limit: 50 } } })),
  });
}

export function useImportRun(runId: string) {
  return useQuery<ImportRun, ApiError>({
    queryKey: [...importKey, "run", runId],
    queryFn: () =>
      call(api.GET("/api/v1/imports/{run_id}", { params: { path: { run_id: runId } } })),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useImportRows(
  runId: string,
  reason: string | undefined,
  after: number | undefined,
) {
  return useQuery<Schemas["ImportRowPage"], ApiError>({
    queryKey: [...importKey, "rows", runId, reason, after],
    queryFn: () =>
      call(
        api.GET("/api/v1/imports/{run_id}/rows", {
          params: { path: { run_id: runId }, query: { limit: 50, reason, after } },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

/** Stage a file. 201 is a new run; 200 means the same file was staged before. */
export function useStageFile() {
  const qc = useQueryClient();
  return useMutation<
    { run: ImportRun; existing: boolean },
    ApiError,
    { file: File; kind: ImportKind }
  >({
    mutationFn: async ({ file, kind }) => {
      let status = 0;
      const run = await call<ImportRun>(
        api
          .POST("/api/v1/imports", {
            params: { query: { kind, file_name: file.name } },
            // The body is the file's bytes, sent as is.
            body: file as unknown as number[],
            bodySerializer: (b: unknown) => b as BodyInit,
            headers: { "Content-Type": "application/octet-stream" },
          })
          .then((r) => {
            status = r.response.status;
            return r;
          }),
      );
      return { run, existing: status === 200 };
    },
    onSuccess: () => qc.invalidateQueries({ queryKey: importKey }),
  });
}

export function useDownloadProductTemplate() {
  return useMutation<string, ApiError, void>({
    mutationFn: async () => {
      let name = "product-import-template.csv";
      const blob = await call<Blob>(
        api.GET("/api/v1/imports/product-template", { parseAs: "blob" }).then((r) => {
          name = fileNameOf(r.response, name);
          return r as unknown as { data?: Blob; error?: unknown; response: Response };
        }),
      );
      saveFile(blob, name);
      return name;
    },
  });
}

/** Parse (again) with the mappings approved now. */
export function useParseRun(run: ImportRun) {
  const qc = useQueryClient();
  return useMutation<ImportRun, ApiError, void>({
    mutationFn: () =>
      call(
        api.POST("/api/v1/imports/{run_id}/parse", {
          params: { path: { run_id: run.id } },
          body: { expected_version: run.version },
        }),
      ),
    onSuccess: (next) => {
      qc.setQueryData([...importKey, "run", run.id], next);
      void qc.invalidateQueries({ queryKey: importKey });
    },
  });
}

/** Ask for drafts (202: a queued step the worker runs as this user). */
export function useDraftRun(run: ImportRun) {
  const qc = useQueryClient();
  return useMutation<ImportStep, ApiError, void>({
    mutationFn: () =>
      call(
        api.POST("/api/v1/imports/{run_id}/draft", {
          params: { path: { run_id: run.id } },
          body: { expected_version: run.version },
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: [...importKey, "steps", run.id] }),
  });
}

/** Submit or approve every record the run drafted, or link its items to suppliers (202: a queued step). */
export function useBatchStep(runId: string) {
  const qc = useQueryClient();
  return useMutation<ImportStep, ApiError, { step: Schemas["BatchStep"]; key: string }>({
    mutationFn: ({ step, key }) =>
      call(
        api.POST("/api/v1/imports/{run_id}/{step}", {
          params: { path: { run_id: runId, step }, header: { "Idempotency-Key": key } },
          body: {},
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: [...importKey, "steps", runId] }),
  });
}

/** A run's steps, newest first. Polls while one is queued; refreshes the run and catalogue when one finishes. */
export function useImportSteps(runId: string) {
  const qc = useQueryClient();
  return useQuery<ImportStep[], ApiError>({
    queryKey: [...importKey, "steps", runId],
    queryFn: async () => {
      const page = await call(
        api.GET("/api/v1/imports/{run_id}/steps", { params: { path: { run_id: runId } } }),
      );
      if (!page.items.some((s) => s.status === "queued")) {
        void qc.invalidateQueries({ queryKey: [...importKey, "run", runId] });
        void qc.invalidateQueries({ queryKey: catalogueKey });
      }
      return page.items;
    },
    refetchInterval: (q) => (q.state.data?.some((s) => s.status === "queued") ? 1500 : false),
  });
}

export function useFormMappings(status?: Schemas["FormMappingStatusDto"]) {
  return useQuery<FormMapping[], ApiError>({
    queryKey: [...importKey, "mappings", status],
    queryFn: async () => {
      const items: FormMapping[] = [];
      let after: string | undefined;
      for (let i = 0; i < 20; i++) {
        const page = await call(
          api.GET("/api/v1/imports/form-mappings", {
            params: { query: { status, limit: 200, after } },
          }),
        );
        items.push(...page.items);
        if (!page.next_cursor) break;
        after = page.next_cursor;
      }
      return items;
    },
  });
}

export function useProposeMapping() {
  const qc = useQueryClient();
  return useMutation<FormMapping, ApiError, { body: FormMappingRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/imports/form-mappings", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: [...importKey, "mappings"] }),
  });
}

export function useReviewMapping() {
  const qc = useQueryClient();
  return useMutation<FormMapping, ApiError, { mapping: FormMapping; step: "approve" | "retire" }>({
    mutationFn: ({ mapping, step }) =>
      call(
        api.POST("/api/v1/imports/form-mappings/{mapping_id}/{step}", {
          params: { path: { mapping_id: mapping.id, step } },
          body: { expected_version: mapping.version },
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: [...importKey, "mappings"] }),
  });
}

/** Propose several mappings, one after another; stops at the first that is refused. */
export function useProposeMappings() {
  const qc = useQueryClient();
  return useMutation<number, ApiError, FormMappingRequest[]>({
    mutationFn: async (bodies) => {
      for (const body of bodies)
        await call(
          api.POST("/api/v1/imports/form-mappings", {
            params: { header: { "Idempotency-Key": newIdempotencyKey() } },
            body,
          }),
        );
      return bodies.length;
    },
    // Those before a refusal are saved, so the list is read again either way.
    onSettled: () => qc.invalidateQueries({ queryKey: [...importKey, "mappings"] }),
  });
}

/** Approve several mappings, one after another; stops at the first that is refused. */
export function useApproveMappings() {
  const qc = useQueryClient();
  return useMutation<number, ApiError, FormMapping[]>({
    mutationFn: async (mappings) => {
      for (const m of mappings)
        await call(
          api.POST("/api/v1/imports/form-mappings/{mapping_id}/{step}", {
            params: { path: { mapping_id: m.id, step: "approve" } },
            body: { expected_version: m.version },
          }),
        );
      return mappings.length;
    },
    onSettled: () => qc.invalidateQueries({ queryKey: [...importKey, "mappings"] }),
  });
}
