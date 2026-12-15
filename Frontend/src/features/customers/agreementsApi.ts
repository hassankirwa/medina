//! Price agreement calls (plan `sales-customers` phase 3): list, read, draft a new agreement
//! with its first request, draft an amendment (both answer with the drafted request), and what a customer pays at a site. Deciding
//! a request uses the price change calls (`useStepPriceChange`). Keys sit under the pricing
//! key, so an approval anywhere refreshes the agreements too. One Idempotency-Key per intent.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { pricingKey, type PriceChange } from "../products/pricingApi";
import type { Agreement, AgreementStatus, CustomerPrices } from "./agreements";

const agreementsKey = [...pricingKey, "agreements"] as const;

export interface AgreementFilter {
  status?: AgreementStatus;
  branch_id?: string;
  customer_id?: string;
  ending_within_days?: number;
}

export function useAgreements(filter: AgreementFilter, enabled = true) {
  return useQuery<Schemas["PriceAgreementList"], ApiError>({
    queryKey: [...agreementsKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/price-agreements", {
          params: {
            query: {
              ...(filter.status ? { status: filter.status } : {}),
              ...(filter.branch_id ? { branch_id: filter.branch_id } : {}),
              ...(filter.customer_id ? { customer_id: filter.customer_id } : {}),
              ...(filter.ending_within_days != null
                ? { ending_within_days: filter.ending_within_days }
                : {}),
            },
          },
        }),
      ),
    enabled,
    placeholderData: keepPreviousData,
  });
}

export function useAgreement(id: string, enabled = true) {
  return useQuery<Agreement, ApiError>({
    queryKey: [...agreementsKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/price-agreements/{agreement_id}", {
          params: { path: { agreement_id: id } },
        }),
      ),
    enabled,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** Both calls answer with the request they drafted; its agreement is read afresh. */
function useAgreementSaved() {
  const qc = useQueryClient();
  return (change: PriceChange) => {
    qc.setQueryData([...pricingKey, "change", change.id], change);
    void qc.invalidateQueries({ queryKey: agreementsKey });
    void qc.invalidateQueries({ queryKey: [...pricingKey, "changes"] });
  };
}

export function useCreateAgreement() {
  const saved = useAgreementSaved();
  return useMutation<
    PriceChange,
    ApiError,
    { body: Schemas["PriceAgreementRequest"]; key: string }
  >({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/price-agreements", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

export function useAmendAgreement(id: string) {
  const saved = useAgreementSaved();
  return useMutation<
    PriceChange,
    ApiError,
    { body: Schemas["PriceAgreementAmendment"]; key: string }
  >({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/price-agreements/{agreement_id}/changes", {
          params: { path: { agreement_id: id }, header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: saved,
  });
}

/** Each sale unit's price for the customer at the site today, and where it comes from (one
 *  query shared by every screen and line that asks). */
export function customerPricesQuery(
  customerId: string,
  skuId: string | null | undefined,
  branchId: string | null | undefined,
) {
  return {
    queryKey: [...agreementsKey, "customer-prices", customerId, skuId, branchId],
    queryFn: () =>
      call<CustomerPrices>(
        api.GET("/api/v1/customers/{customer_id}/prices", {
          params: {
            path: { customer_id: customerId },
            query: { sku_id: skuId!, branch_id: branchId! },
          },
        }),
      ),
    enabled: !!customerId && !!skuId && !!branchId,
  };
}

export function useCustomerPrices(
  customerId: string,
  skuId: string | null | undefined,
  branchId: string | null | undefined,
) {
  return useQuery<CustomerPrices, ApiError>({
    ...customerPricesQuery(customerId, skuId, branchId),
    enabled: !!skuId && !!branchId,
    placeholderData: keepPreviousData,
  });
}
