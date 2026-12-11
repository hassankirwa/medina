//! M-Pesa and bank statement calls and the cheque register (plan `finance` phase 6; designs
//! F7, F8). A match records a payment, so it carries an Idempotency-Key; every decision
//! carries the line's version last read.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { customersKey } from "../../customers/api";
import { financeKey, receivablesKey } from "../api";

export type StatementLine = Schemas["StatementFileLineDto"];
export type StatementImport = Schemas["StatementImportDto"];
export type StatementSource = Schemas["StatementSourceDto"];
export type LineStatus = Schemas["StatementLineStatusDto"];
export type MatchReason = Schemas["MatchReasonDto"];
export type Cheque = Schemas["ChequeDto"];
export type ChequeStep = Schemas["ChequeStepDto"];

const linesKey = [...financeKey, "statement-lines"] as const;
const importsKey = [...financeKey, "statement-imports"] as const;
const chequesKey = [...financeKey, "cheques"] as const;
const paymentsKey = [...financeKey, "payments"] as const;

/** Every line of a journal, newest first (the queue screens count and filter them). */
export function useStatementLines(journalId: string | undefined) {
  return useQuery<StatementLine[], ApiError>({
    queryKey: [...linesKey, journalId],
    queryFn: async () => {
      const out: StatementLine[] = [];
      let after: string | undefined;
      // A journal's lines in pages of 200; a few thousand at most between closes.
      for (let i = 0; i < 25; i += 1) {
        const page = await call(
          api.GET("/api/v1/finance/statement-lines", {
            params: { query: { journal_id: journalId as string, limit: 200, after } },
          }),
        );
        out.push(...page.items);
        if (!page.next_cursor) break;
        after = page.next_cursor;
      }
      return out;
    },
    enabled: !!journalId,
    placeholderData: keepPreviousData,
  });
}

export function useStatementImports(journalId: string | undefined) {
  return useQuery<Schemas["StatementImportPage"], ApiError>({
    queryKey: [...importsKey, journalId],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/statement-imports", {
          params: { query: { journal_id: journalId as string, limit: 20 } },
        }),
      ),
    enabled: !!journalId,
  });
}

function useLinesChanged() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: linesKey });
    void qc.invalidateQueries({ queryKey: importsKey });
    void qc.invalidateQueries({ queryKey: chequesKey });
    // Matching records payments, a bounce reverses one: balances and entries move.
    void qc.invalidateQueries({ queryKey: paymentsKey });
    void qc.invalidateQueries({ queryKey: [...financeKey, "customer-open"] });
    void qc.invalidateQueries({ queryKey: [...financeKey, "entries"] });
    void qc.invalidateQueries({ queryKey: [...financeKey, "entry"] });
    void qc.invalidateQueries({ queryKey: receivablesKey });
    void qc.invalidateQueries({ queryKey: customersKey });
  };
}

/** Imports a statement file; the answer is the import with the lines it brought in. */
export function useImportStatement() {
  const changed = useLinesChanged();
  return useMutation<StatementImport, ApiError, { journalId: string; file: File }>({
    mutationFn: ({ journalId, file }) =>
      call(
        api.POST("/api/v1/finance/statement-imports", {
          params: { query: { journal_id: journalId, file_name: file.name } },
          // The body is the file's bytes, sent as is.
          body: file as unknown as number[],
          bodySerializer: (b: unknown) => b as BodyInit,
          headers: { "Content-Type": "application/octet-stream" },
        }),
      ),
    onSuccess: changed,
  });
}

export function useMatchLine() {
  const changed = useLinesChanged();
  return useMutation<
    StatementLine,
    ApiError,
    { id: string; body: Schemas["StatementLineMatchRequest"]; key: string }
  >({
    mutationFn: ({ id, body, key }) =>
      call(
        api.POST("/api/v1/finance/statement-lines/{line_id}/match", {
          params: { path: { line_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

/** Splits a line of money in across customers (G3). */
export function useSplitLine() {
  const changed = useLinesChanged();
  return useMutation<
    StatementLine,
    ApiError,
    { id: string; body: Schemas["StatementLineSplitRequest"]; key: string }
  >({
    mutationFn: ({ id, body, key }) =>
      call(
        api.POST("/api/v1/finance/statement-lines/{line_id}/split", {
          params: { path: { line_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: changed,
  });
}

export function useBounceLine() {
  const changed = useLinesChanged();
  return useMutation<StatementLine, ApiError, { id: string; expected_version: number }>({
    mutationFn: ({ id, expected_version }) =>
      call(
        api.POST("/api/v1/finance/statement-lines/{line_id}/bounce", {
          params: { path: { line_id: id } },
          body: { expected_version },
        }),
      ),
    onSuccess: changed,
  });
}

export function useSetAside() {
  const changed = useLinesChanged();
  return useMutation<
    StatementLine,
    ApiError,
    { id: string; expected_version: number; reason: string }
  >({
    mutationFn: ({ id, expected_version, reason }) =>
      call(
        api.POST("/api/v1/finance/statement-lines/{line_id}/set-aside", {
          params: { path: { line_id: id } },
          body: { expected_version, reason },
        }),
      ),
    onSuccess: changed,
  });
}

export function useCheques(open: boolean) {
  return useQuery<Schemas["ChequePage"], ApiError>({
    queryKey: [...chequesKey, open],
    queryFn: () =>
      call(
        api.GET("/api/v1/finance/cheques", {
          params: { query: { open, limit: 200 } },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useChequeStep() {
  const qc = useQueryClient();
  return useMutation<
    Cheque,
    ApiError,
    { id: string; step: ChequeStep; expected_version: number; date: string }
  >({
    mutationFn: ({ id, step, expected_version, date }) =>
      call(
        api.POST("/api/v1/finance/cheques/{payment_id}/{step}", {
          params: { path: { payment_id: id, step } },
          body: { expected_version, date },
        }),
      ),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: chequesKey });
      void qc.invalidateQueries({ queryKey: paymentsKey });
    },
  });
}
