//! Finance's governed settings calls (plan `finance` phases 3 and 7; ADR 0007): the account
//! mapping (A3, `/settings/finance-accounts`), tax codes (A4, `/settings/finance-tax`),
//! invoicing (A4, `/settings/finance-invoicing`) and the document details branded documents
//! print (`/settings/organization-documents`) and credit control (phase 8.7,
//! `/settings/finance-credit-control`). The keys share one proposal flow and differ
//! only in their value, so one set of hooks serves them all.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../../api/client";
import { financeKey } from "../api";

export type SettingKind = "accounts" | "tax" | "invoicing" | "documents" | "credit" | "payments";
export type AccountMapping = Schemas["AccountMappingDto"];
export type TaxValue = Schemas["TaxSettingsValueDto"];
export type TaxCode = Schemas["TaxCodeDto"];
export type InvoicingValue = Schemas["InvoicingValueDto"];
export type DocumentsValue = Schemas["DocumentDetailsValueDto"];
export type CreditControlValue = Schemas["CreditControlValueDto"];
export type PaymentAccountsValue = Schemas["PaymentAccountsValueDto"];
export type PaymentAccountValue = Schemas["PaymentAccountValueDto"];
export type ValueOf<K extends SettingKind> = K extends "accounts"
  ? AccountMapping
  : K extends "invoicing"
    ? InvoicingValue
    : K extends "documents"
      ? DocumentsValue
      : K extends "credit"
        ? CreditControlValue
        : K extends "payments"
          ? PaymentAccountsValue
          : TaxValue;
export type Proposal<K extends SettingKind> = K extends "accounts"
  ? Schemas["AccountMappingProposalDto"]
  : K extends "invoicing"
    ? Schemas["InvoicingProposalDto"]
    : K extends "documents"
      ? Schemas["DocumentDetailsProposalDto"]
      : K extends "credit"
        ? Schemas["CreditControlProposalDto"]
        : K extends "payments"
          ? Schemas["PaymentAccountsProposalDto"]
          : Schemas["TaxProposalDto"];
export type ProposalStep = "submit" | "withdraw" | "approve" | "reject";

interface Settings<K extends SettingKind> {
  effective?: Proposal<K> | null;
  pending: Proposal<K>[];
  /** Branch payment accounts: the server's first proposal for the organization's branches. */
  sample?: ValueOf<K>;
}
interface History<K extends SettingKind> {
  items: Proposal<K>[];
  next_before?: string | null;
}

/*
 * The two keys have the same paths below their base and the same proposal fields; only
 * `value` differs. openapi-fetch types each path literally, so the calls go through the tax
 * path's types and the results are read back as the key's own shapes.
 */
const BASE = {
  accounts: "/api/v1/settings/finance-accounts",
  tax: "/api/v1/settings/finance-tax",
  invoicing: "/api/v1/settings/finance-invoicing",
  documents: "/api/v1/settings/organization-documents",
  credit: "/api/v1/settings/finance-credit-control",
  payments: "/api/v1/settings/branch-payment-accounts",
} as const;
type Base = typeof BASE.tax;
const base = (kind: SettingKind) => BASE[kind] as Base;
const settingsKey = (kind: SettingKind) => [...financeKey, "settings", kind] as const;

export function useFinanceSettings<K extends SettingKind>(kind: K, enabled = true) {
  return useQuery<Settings<K>, ApiError>({
    queryKey: settingsKey(kind),
    queryFn: () => call(api.GET(base(kind))) as Promise<Settings<K>>,
    enabled,
  });
}

export function useFinanceSettingsHistory<K extends SettingKind>(
  kind: K,
  limit: number,
  enabled = true,
) {
  return useQuery<History<K>, ApiError>({
    queryKey: [...settingsKey(kind), "history", limit],
    queryFn: () =>
      call(api.GET(`${base(kind)}/history` as const, { params: { query: { limit } } })) as Promise<
        History<K>
      >,
    enabled,
    placeholderData: keepPreviousData,
  });
}

function useChanged(kind: SettingKind) {
  const qc = useQueryClient();
  return () => void qc.invalidateQueries({ queryKey: settingsKey(kind) });
}

export function useProposeFinanceSetting<K extends SettingKind>(kind: K) {
  const changed = useChanged(kind);
  return useMutation<Proposal<K>, ApiError, { value: ValueOf<K>; comment: string; key: string }>({
    mutationFn: ({ value, comment, key }) =>
      call(
        api.POST(`${base(kind)}/proposals` as const, {
          params: { header: { "Idempotency-Key": key } },
          body: { value: value as TaxValue, comment },
        }),
      ) as Promise<Proposal<K>>,
    onSuccess: changed,
  });
}

export function useUpdateFinanceProposal<K extends SettingKind>(kind: K) {
  const changed = useChanged(kind);
  return useMutation<
    Proposal<K>,
    ApiError,
    { id: string; expected_version: number; value?: ValueOf<K>; comment?: string }
  >({
    mutationFn: ({ id, value, ...rest }) =>
      call(
        api.PATCH(`${base(kind)}/proposals/{proposal_id}` as const, {
          params: { path: { proposal_id: id } },
          body: { ...rest, value: value as TaxValue | undefined },
        }),
      ) as Promise<Proposal<K>>,
    onSuccess: changed,
  });
}

export function useStepFinanceProposal<K extends SettingKind>(kind: K) {
  const changed = useChanged(kind);
  return useMutation<
    Proposal<K>,
    ApiError,
    { id: string; step: ProposalStep; comment?: string; key: string }
  >({
    mutationFn: ({ id, step, comment, key }) =>
      call(
        api.POST(`${base(kind)}/proposals/{proposal_id}/{step}` as const, {
          params: { path: { proposal_id: id, step }, header: { "Idempotency-Key": key } },
          body: { comment: comment || null },
        }),
      ) as Promise<Proposal<K>>,
    onSuccess: changed,
  });
}
