//! Typed API client. Types come from Backend/docs/api/openapi.json (`npm run gen:api`).
//! Every call goes through `call()`, which turns the backend's error envelope
//! `{code, message, request_id, details}` into an `ApiError`.

import createClient, { type Middleware } from "openapi-fetch";
import type { components, paths } from "./schema";

export type Schemas = components["schemas"];
export type Me = Schemas["MeResponse"];
export type BranchAccess = Schemas["BranchAccessDto"];
export type Branch = Schemas["BranchDto"];

export interface FieldError {
  field: string;
  message: string;
}

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly requestId: string | null;
  readonly fields: FieldError[];
  /** The envelope's other details (e.g. `candidates` on POSSIBLE_DUPLICATE). */
  readonly details: Record<string, unknown>;

  constructor(opts: {
    status: number;
    code: string;
    message: string;
    requestId?: string | null;
    fields?: FieldError[];
    details?: Record<string, unknown>;
    cause?: unknown;
  }) {
    super(opts.message, { cause: opts.cause });
    this.name = "ApiError";
    this.status = opts.status;
    this.code = opts.code;
    this.requestId = opts.requestId ?? null;
    this.fields = opts.fields ?? [];
    this.details = opts.details ?? {};
  }

  /** The request never got an answer (offline, DNS, API down behind the proxy). */
  get isNetwork(): boolean {
    return this.status === 0;
  }
}

/** How the client reaches the signed-in session without importing React state. */
export interface AuthBridge {
  getAccessToken(): Promise<string | null>;
  /** The API rejected the token (expired, revoked, signed out elsewhere). */
  onUnauthorized(): void;
}

let bridge: AuthBridge = {
  getAccessToken: async () => null,
  onUnauthorized: () => {},
};

export function setAuthBridge(next: AuthBridge): void {
  bridge = next;
}

const authMiddleware: Middleware = {
  async onRequest({ request }) {
    const token = await bridge.getAccessToken();
    if (token) request.headers.set("Authorization", `Bearer ${token}`);
    return request;
  },
  onResponse({ response }) {
    if (response.status === 401) bridge.onUnauthorized();
    return response;
  },
};

// Same-origin: Vite proxies /api in development; production serves both behind one host.
// `fetch` is looked up per call, so test doubles and service workers installed
// after this module loads still see the request.
export const api = createClient<paths>({
  baseUrl: globalThis.location?.origin ?? "",
  fetch: (request) => globalThis.fetch(request),
});
api.use(authMiddleware);

interface ErrorEnvelope {
  code?: string;
  message?: string;
  request_id?: string | null;
  details?: { fields?: FieldError[] } & Record<string, unknown>;
}

/** Await an openapi-fetch call and return its data, or throw `ApiError`. */
export async function call<T>(
  request: Promise<{ data?: T; error?: unknown; response: Response }>,
): Promise<T> {
  let result: { data?: T; error?: unknown; response: Response };
  try {
    result = await request;
  } catch (cause) {
    throw new ApiError({
      status: 0,
      code: "NETWORK",
      message: "Medina can't be reached. Check your connection and try again.",
      cause,
    });
  }
  const { data, error, response } = result;
  if (response.ok) return data as T;

  const body = (error ?? {}) as ErrorEnvelope;
  // A proxy with no API behind it answers 502/504 without our envelope.
  if (!body.code && response.status >= 502) {
    throw new ApiError({
      status: 0,
      code: "NETWORK",
      message: "Medina can't be reached. Check your connection and try again.",
    });
  }
  throw new ApiError({
    status: response.status,
    code: body.code ?? `HTTP_${response.status}`,
    message: body.message ?? response.statusText ?? "Something went wrong.",
    requestId: body.request_id ?? response.headers.get("x-request-id"),
    fields: body.details?.fields ?? [],
    details: body.details ?? {},
  });
}
