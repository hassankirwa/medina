//! A delivery run's money (plan `finance-revision` F4): the driver's private link (no sign-in),
//! the public driver page it opens, and the run's cash: expected, collected, difference.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";

export type DriverLink = Schemas["DriverLinkDto"];
export type DriverRun = Schemas["DriverRunDto"];
export type DriverStop = Schemas["DriverStopDto"];
export type RunCash = Schemas["RunCashDto"];

const key = ["run-money"] as const;

export function useRunCash(runId: string, enabled = true) {
  return useQuery<RunCash, ApiError>({
    queryKey: [...key, "cash", runId],
    queryFn: () =>
      call(api.GET("/api/v1/delivery-runs/{run_id}/cash", { params: { path: { run_id: runId } } })),
    enabled,
    retry: false,
  });
}

export function useCreateDriverLink(runId: string) {
  return useMutation<DriverLink, ApiError, void>({
    mutationFn: () =>
      call(
        api.POST("/api/v1/delivery-runs/{run_id}/driver-link", {
          params: { path: { run_id: runId } },
        }),
      ),
  });
}

export function useCancelDriverLink(runId: string) {
  const qc = useQueryClient();
  return useMutation<unknown, ApiError, void>({
    mutationFn: () =>
      call(
        api.POST("/api/v1/delivery-runs/{run_id}/driver-link/cancel", {
          params: { path: { run_id: runId } },
        }),
      ),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  });
}

/** The driver's page: no sign-in, refreshed every 5 seconds; 404 once the link stops. */
export function useDriverRun(token: string) {
  return useQuery<DriverRun, ApiError>({
    queryKey: [...key, "driver", token],
    queryFn: () => call(api.GET("/api/v1/driver-runs/{token}", { params: { path: { token } } })),
    refetchInterval: (q) => (q.state.error?.status === 404 ? false : 5_000),
    retry: false,
  });
}

/** The full address of a driver link, to copy or send. */
export const driverUrl = (path: string) =>
  `${window.location.origin}${path.startsWith("/") ? path : `/${path}`}`;
