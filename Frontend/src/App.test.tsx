import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { describe, expect, it } from "vitest";
import { App } from "./App";
import { createMockSession } from "./mocks/mockSession";
import { server } from "./test/setup";

function signInAs(persona: string, path = "/workspace") {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("signed-in flow", () => {
  it("asks a multi-branch user for a branch, then opens the workspace", async () => {
    signInAs("agent");
    expect(
      await screen.findByRole("heading", { name: /where are you working today/i }),
    ).toBeVisible();

    await userEvent.click(screen.getByRole("radio", { name: /Mombasa branch/ }));

    expect(await screen.findByRole("heading", { name: "Your workspace" })).toBeVisible();
    const grid = screen.getByRole("list", { name: "Modules" });
    expect(within(grid).getByRole("link", { name: "Sales" })).toBeVisible();
    expect(within(grid).queryByRole("link", { name: "User Administration" })).toBeNull();
    expect(screen.getByText("Current branch:").parentElement).toHaveTextContent("Mombasa branch");
  });

  it("filters modules from the search box and opens the first on Enter", async () => {
    signInAs("director");
    const search = await screen.findByRole("searchbox", { name: "Search modules" });
    await userEvent.type(search, "lpo{Enter}");
    // Procurement is built: Enter opens its purchase orders.
    expect(await screen.findByRole("heading", { level: 1, name: "Purchase orders" })).toBeVisible();
  });

  it("refuses a module outside the user's roles", async () => {
    // /m/telesales was a module of its own; it redirects to the Sales module's call desk.
    signInAs("admin", "/m/telesales");
    expect(await screen.findByRole("heading", { name: "No access to Sales" })).toBeVisible();
  });
});

describe("account problems", () => {
  it("shows the not-set-up screen for ACCOUNT_NOT_PROVISIONED", async () => {
    signInAs("outsider");
    expect(await screen.findByRole("heading", { name: /isn't set up yet/ })).toBeVisible();
    expect(screen.getByText("outsider@medina.test")).toBeVisible();
  });

  it("shows the suspended screen for ACCOUNT_DISABLED", async () => {
    signInAs("suspended");
    expect(await screen.findByRole("heading", { name: /suspended/ })).toBeVisible();
  });

  it("shows session expired when the API rejects the token", async () => {
    server.use(
      http.get("*/api/v1/me", () =>
        HttpResponse.json(
          { code: "UNAUTHENTICATED", message: "Token revoked", details: {} },
          { status: 401 },
        ),
      ),
    );
    signInAs("director");
    expect(await screen.findByRole("heading", { name: /session has ended/ })).toBeVisible();
  });

  it("offers a retry when the API can't be reached", async () => {
    server.use(http.get("*/api/v1/me", () => HttpResponse.error()));
    signInAs("director");
    expect(
      await screen.findByRole("heading", { name: /can't be reached/ }, { timeout: 5000 }),
    ).toBeVisible();
    server.resetHandlers();
    await userEvent.click(screen.getByRole("button", { name: /try again/i }));
    expect(await screen.findByRole("heading", { name: "Your workspace" })).toBeVisible();
  });
});
