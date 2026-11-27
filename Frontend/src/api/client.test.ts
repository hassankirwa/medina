import { http, HttpResponse } from "msw";
import { describe, expect, it } from "vitest";
import { server } from "../test/setup";
import { api, ApiError, call } from "./client";

describe("call", () => {
  it("returns data on success", async () => {
    server.use(http.post("*/api/v1/me/sign-out", () => new HttpResponse(null, { status: 204 })));
    await expect(call(api.POST("/api/v1/me/sign-out"))).resolves.toBeUndefined();
  });

  it("turns the error envelope into ApiError with field errors", async () => {
    server.use(
      http.put("*/api/v1/me/working-branch", () =>
        HttpResponse.json(
          {
            code: "VALIDATION_FAILED",
            message: "Check the highlighted fields.",
            request_id: "req-1",
            details: { fields: [{ field: "branch_id", message: "must be a UUID" }] },
          },
          { status: 422 },
        ),
      ),
    );
    const err = await call(
      api.PUT("/api/v1/me/working-branch", { body: { branch_id: "x" } }),
    ).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(err).toMatchObject({
      status: 422,
      code: "VALIDATION_FAILED",
      requestId: "req-1",
      fields: [{ field: "branch_id", message: "must be a UUID" }],
    });
  });

  it("treats a gateway error without an envelope as unreachable", async () => {
    server.use(http.get("*/api/v1/me", () => new HttpResponse("Bad gateway", { status: 502 })));
    const err = (await call(api.GET("/api/v1/me")).catch((e: unknown) => e)) as ApiError;
    expect(err.isNetwork).toBe(true);
  });

  it("treats a failed fetch as unreachable", async () => {
    server.use(http.get("*/api/v1/me", () => HttpResponse.error()));
    const err = (await call(api.GET("/api/v1/me")).catch((e: unknown) => e)) as ApiError;
    expect(err.code).toBe("NETWORK");
  });
});
