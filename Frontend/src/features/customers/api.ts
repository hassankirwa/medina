//! Customer calls (plan `sales-customers` phase 1): the list, one customer, creating and
//! editing (whole record, `expected_version` on an edit), the duplicate check, holds and
//! blocks, the history and the delivery routes. Creating sends one Idempotency-Key per
//! intent; a POSSIBLE_DUPLICATE answer carries the candidates in `details.candidates`.

import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";

export type Customer = Schemas["CustomerDto"];
export type CustomerSummary = Schemas["CustomerSummaryDto"];
export type CustomerPage = Schemas["CustomerPage"];
export type CustomerRequest = Schemas["CustomerRequest"];
export type CustomerType = Schemas["CustomerTypeDto"];
export type CustomerStatus = Schemas["CustomerStatusDto"];
export type PaymentTerms = Schemas["PaymentTermsDto"];
export type DocumentStyle = Schemas["DocumentStyleDto"];
export type PriceLevel = Schemas["PriceLevelDto"];
export type ContactPurpose = Schemas["ContactPurposeDto"];
export type Weekday = Schemas["WeekdayDto"];
export type DuplicateCandidate = Schemas["DuplicateCandidateDto"];
export type DeliveryRoute = Schemas["DeliveryRouteDto"];
export type AuditEvent = Schemas["AuditEventDto"];

export const customersKey = ["customers"] as const;

export interface CustomerFilter {
  q?: string;
  branch_id?: string;
  customer_type?: CustomerType;
  route_id?: string;
  status?: CustomerStatus;
  over_limit?: boolean;
  limit?: number;
}

export function useCustomers(filter: CustomerFilter) {
  return useQuery<CustomerPage, ApiError>({
    queryKey: [...customersKey, "list", filter],
    queryFn: () =>
      call(
        api.GET("/api/v1/customers", {
          params: {
            query: {
              ...(filter.q ? { q: filter.q } : {}),
              ...(filter.branch_id ? { branch_id: filter.branch_id } : {}),
              ...(filter.customer_type ? { customer_type: filter.customer_type } : {}),
              ...(filter.route_id ? { route_id: filter.route_id } : {}),
              ...(filter.status ? { status: filter.status } : {}),
              ...(filter.over_limit ? { over_limit: true } : {}),
              limit: filter.limit ?? 50,
            },
          },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useCustomer(id: string, enabled = true) {
  return useQuery<Customer, ApiError>({
    enabled: !!id && enabled,
    queryKey: [...customersKey, "one", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/customers/{customer_id}", {
          params: { path: { customer_id: id } },
        }),
      ),
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export function useCustomerHistory(id: string) {
  return useQuery<Schemas["AuditEventPage"], ApiError>({
    queryKey: [...customersKey, "history", id],
    queryFn: () =>
      call(
        api.GET("/api/v1/customers/{customer_id}/history", {
          params: { path: { customer_id: id }, query: { limit: 100 } },
        }),
      ),
  });
}

/** Delivery routes; with a branch, only that branch's. */
export function useDeliveryRoutes(branchId?: string | null) {
  return useQuery<Schemas["DeliveryRouteList"], ApiError>({
    queryKey: [...customersKey, "routes", branchId ?? "all"],
    queryFn: () =>
      call(
        api.GET("/api/v1/delivery-routes", {
          params: { query: branchId ? { branch_id: branchId } : {} },
        }),
      ),
    staleTime: 5 * 60_000,
  });
}

function useSave() {
  const qc = useQueryClient();
  return (c: Customer) => {
    qc.setQueryData([...customersKey, "one", c.id], c);
    void qc.invalidateQueries({ queryKey: [...customersKey, "list"] });
    void qc.invalidateQueries({ queryKey: [...customersKey, "history", c.id] });
  };
}

export function useCreateCustomer() {
  const save = useSave();
  return useMutation<Customer, ApiError, { body: CustomerRequest; key: string }>({
    mutationFn: ({ body, key }) =>
      call(
        api.POST("/api/v1/customers", {
          params: { header: { "Idempotency-Key": key } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

export function useUpdateCustomer(id: string) {
  const save = useSave();
  return useMutation<Customer, ApiError, CustomerRequest>({
    mutationFn: (body) =>
      call(
        api.PUT("/api/v1/customers/{customer_id}", {
          params: { path: { customer_id: id } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

export function useSetCustomerStatus(id: string) {
  const save = useSave();
  return useMutation<
    Customer,
    ApiError,
    { status: CustomerStatus; reason: string; expected_version: number }
  >({
    mutationFn: (body) =>
      call(
        api.POST("/api/v1/customers/{customer_id}/status", {
          params: { path: { customer_id: id } },
          body,
        }),
      ),
    onSuccess: save,
  });
}

/** The candidates a POSSIBLE_DUPLICATE refusal carries, or none. */
export function duplicateCandidates(error: ApiError | null | undefined): DuplicateCandidate[] {
  if (!error || error.code !== "POSSIBLE_DUPLICATE") return [];
  const list = error.details.candidates;
  return Array.isArray(list) ? (list as DuplicateCandidate[]) : [];
}
