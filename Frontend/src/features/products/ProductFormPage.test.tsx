import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { http, HttpResponse } from "msw";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";
import { server } from "../../test/setup";

const SEEDED_PRODUCT = "10000000-0000-4000-8000-000000000005";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("new product page", () => {
  it("stops a save before any write and names what is missing", async () => {
    let writes = 0;
    server.events.on("request:start", ({ request }) => {
      if (request.method !== "GET") writes++;
    });
    signInAs("steward", "/products/new");
    await userEvent.click(await screen.findByRole("button", { name: "Save as draft" }));
    expect(await screen.findByText("Some fields need attention before saving.")).toBeVisible();
    expect(screen.getByText("Choose the unit stock is counted in.")).toBeVisible();
    expect(writes).toBe(0);
    server.events.removeAllListeners();
  });

  it("saves a non-medicine as product and SKU drafts, then opens it for editing", async () => {
    signInAs("steward", "/products/new");
    await userEvent.selectOptions(await screen.findByLabelText("Kind"), "other");
    await userEvent.type(screen.getByLabelText("Product name"), "Synthetic gauze roll");
    await userEvent.type(screen.getByLabelText("Base unit", { exact: true }), "piece");
    await userEvent.type(screen.getByLabelText("Presentation"), "roll");
    await userEvent.click(screen.getByRole("radio", { name: /OTC/ }));
    await userEvent.click(screen.getByRole("button", { name: "Save as draft" }));

    expect(await screen.findByText(/Saved as a draft/)).toBeVisible();
    expect(window.location.pathname).toMatch(/^\/products\/p\/[^/]+\/edit$/);
    expect(await screen.findByText(/^SKU-\d+$/)).toBeVisible();
    expect(screen.getByRole("radio", { name: /OTC/ })).toHaveAttribute("aria-checked", "true");
  });

  it("keeps what saved when a later step fails, and says which step", async () => {
    server.use(
      http.put("*/api/v1/products/:id/profile", () =>
        HttpResponse.json(
          {
            code: "VALIDATION_FAILED",
            message: "request validation failed",
            request_id: "r1",
            details: { fields: [{ field: "ppb_registration_number", message: "too long" }] },
          },
          { status: 422 },
        ),
      ),
    );
    signInAs("steward", "/products/new");
    await userEvent.selectOptions(await screen.findByLabelText("Kind"), "other");
    await userEvent.type(screen.getByLabelText("Product name"), "Synthetic gauze roll");
    await userEvent.type(screen.getByLabelText("Base unit", { exact: true }), "piece");
    await userEvent.type(screen.getByLabelText("Presentation"), "roll");
    await userEvent.type(screen.getByLabelText("PPB registration no."), "X");
    await userEvent.click(screen.getByRole("button", { name: "Save as draft" }));

    expect(await screen.findByText(/Couldn't save the profile/)).toBeVisible();
    expect(screen.getByText("too long")).toBeVisible();
    // The product and SKU drafts exist now: the code shows and the page stays put.
    expect(screen.getByText(/^SKU-\d+$/)).toBeVisible();
    expect(window.location.pathname).toBe("/products/new");
  });

  it("shows an approved product's rules and keeps its identity read-only", async () => {
    signInAs("superadmin", `/products/p/${SEEDED_PRODUCT}/edit`);
    expect(
      await screen.findByText(/Approved name and composition are never rewritten/),
    ).toBeVisible();
    const rules = await screen.findByRole("table", {
      name: "Reorder level and maximum stock by branch",
    });
    expect(within(rules).getByLabelText("Nairobi HQ reorder at")).toHaveValue("300");
    expect(within(rules).getByLabelText("Nairobi HQ max")).toHaveValue("2000");
    // Prices aren't set here: the prices in force show, with the way to change them.
    const pricing = screen.getByRole("region", { name: /Pricing/ });
    expect(await within(pricing).findByText("Wholesale (per pack)")).toBeVisible();
    expect(within(pricing).getByText("KES 760.00")).toBeVisible();
    expect(within(pricing).getByRole("link", { name: "Propose a price change" })).toHaveAttribute(
      "href",
      `/products/p/${SEEDED_PRODUCT}/price-change/new`,
    );
    expect(screen.getByText("Wholesale KES 760.00 / pack")).toBeVisible();
    expect(screen.getByRole("button", { name: "Save changes" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Submit for review" })).toBeNull();
  });

  it("tells a steward without rule rights who sets reorder levels", async () => {
    signInAs("steward", "/products/new");
    expect(await screen.findByText(/Reorder levels are set by a branch manager/)).toBeVisible();
  });
});
