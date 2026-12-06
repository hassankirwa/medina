import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

const row = (table: HTMLElement, name: RegExp) =>
  within(table).getByRole("link", { name }).closest("tr") as HTMLElement;

describe("products catalogue", () => {
  it("lists approved products with stock, nearest expiry and status", async () => {
    signInAs("director", "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    expect(within(row(table, /Paracetamol/)).getByText("Low stock")).toBeVisible();
    expect(within(row(table, /Amoxicillin/)).getByText("In stock")).toBeVisible();
    expect(within(row(table, /Amoxicillin/)).getByText("1,200")).toBeVisible();
    expect(within(row(table, /Metronidazole/)).getByText("Out of stock")).toBeVisible();
    expect(within(row(table, /Oral rehydration/)).getByText("No SKU yet")).toBeVisible();
    expect(within(row(table, /Paracetamol/)).getByText("Analgesics (synthetic)")).toBeVisible();
    // Inactive products stay off the default list.
    expect(within(table).queryByRole("link", { name: /Chloroquine/ })).toBeNull();

    const summary = screen.getByRole("list", { name: "Summary" });
    await waitFor(() => expect(within(summary).getByText("5")).toBeVisible()); // active products
    expect(within(summary).getByText("Arrives with pricing (phase 2)")).toBeVisible();
    expect(screen.getByText(/Showing 1–5 of 5 products/)).toBeVisible();
    expect(screen.getByText(/Prices and margins arrive with pricing \(phase 2\)/)).toBeVisible();
  });

  it("keeps the search, tab and filters in the URL", async () => {
    signInAs("director", "/products?view=low");
    const table = await screen.findByRole("table", { name: "Products" });
    await waitFor(() => expect(within(table).getAllByRole("link")).toHaveLength(1));
    expect(within(table).getByRole("link", { name: /Paracetamol/ })).toBeVisible();
    expect(screen.getByRole("radio", { name: /Low stock/ })).toBeChecked();

    await userEvent.click(screen.getByRole("radio", { name: /Prescription/ }));
    await waitFor(() => expect(window.location.search).toContain("view=rx"));
    await waitFor(() =>
      expect(
        within(screen.getByRole("table", { name: "Products" })).queryByRole("link", {
          name: /Paracetamol/,
        }),
      ).toBeNull(),
    );

    await userEvent.type(screen.getByRole("searchbox", { name: "Search products" }), "salb");
    await waitFor(() => expect(window.location.search).toContain("q=salb"));
    await waitFor(() =>
      expect(
        within(screen.getByRole("table", { name: "Products" })).getAllByRole("link"),
      ).toHaveLength(1),
    );
  });

  it("explains a search that finds nothing, and clears it", async () => {
    signInAs("director", "/products?q=zzzz");
    expect(await screen.findByText("No product matches")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Clear search and filters" }));
    expect(await screen.findByRole("table", { name: "Products" })).toBeVisible();
    expect(screen.getByRole("searchbox", { name: "Search products" })).toHaveValue("");
  });

  it("shows stewards without stock access honest placeholders and the inactive tab", async () => {
    signInAs("steward", "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    expect(within(table).getByText(/Stock \(no access\)/)).toBeVisible();
    expect(screen.getAllByText("Needs stock access").length).toBeGreaterThan(0);
    expect(screen.queryByRole("radio", { name: /Low stock/ })).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Location" })).toBeNull();
    // The steward's tools stay reachable from the module.
    const tools = screen.getByRole("navigation", { name: "Catalogue tools" });
    expect(within(tools).getByRole("link", { name: "Review queue" })).toBeVisible();
    expect(within(tools).getByRole("link", { name: "Import" })).toBeVisible();

    await userEvent.click(screen.getByRole("radio", { name: /Inactive/ }));
    expect(await screen.findByRole("link", { name: /Chloroquine/ })).toBeVisible();
  });

  it("shows the module's sections, with placeholders for later modules", async () => {
    signInAs("director", "/products/price-lists");
    expect(await screen.findByRole("heading", { level: 1, name: "Price lists" })).toBeVisible();
    const nav = screen.getByRole("navigation", { name: "Products sections" });
    expect(within(nav).getByRole("link", { name: "Price lists" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(within(nav).getByRole("link", { name: "Batches & expiry" })).toBeVisible();
    // Stock readers see the adjustment history; posting needs inventory.adjust.post.
    expect(within(nav).getByRole("link", { name: "Stock adjustments" })).toBeVisible();
    await userEvent.click(within(nav).getByRole("link", { name: "Stock take" }));
    expect(await screen.findByText("Arrives with the stock take module")).toBeVisible();
  });
});

describe("product detail", () => {
  async function openParacetamol(persona: string) {
    signInAs(persona, "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    await userEvent.click(within(table).getByRole("link", { name: /Paracetamol/ }));
    return screen.findByRole("heading", { level: 1, name: /Paracetamol \(synthetic\)/ });
  }

  it("shows stock by branch, batches in pick order, movements, units and facts", async () => {
    await openParacetamol("director");
    const stock = await screen.findByRole("table", { name: /Stock of .* by branch/ });
    const msa = within(stock).getByText("Mombasa branch").closest("tr") as HTMLElement;
    expect(within(msa).getByText(/Below reorder level · top up 450/)).toBeVisible();
    expect(within(stock).getByText("Kisumu branch")).toBeVisible();

    const batches = await screen.findByRole("table", { name: "Batches in pick order" });
    const first = within(batches).getAllByText("SYN-PA-2406");
    expect(first).toHaveLength(2); // one per branch, each first to pick there
    expect(within(batches).getAllByText("1st · FEFO")).toHaveLength(2);
    expect(within(batches).getByText("2nd")).toBeVisible();

    const moves = await screen.findByRole("list", { name: "Movements" });
    expect(within(moves).getAllByText(/Goods receipt/).length).toBeGreaterThan(0);
    expect(within(moves).getByText(/damaged in handling/)).toBeVisible();

    expect(await screen.findByRole("list", { name: "Units of SKU-000101" })).toHaveTextContent(
      "1 box=100 tablet",
    );
    const facts = screen.getByRole("region", { name: "Product facts" });
    expect(within(facts).getByText("Analgesics (synthetic)")).toBeVisible();
    expect(within(facts).getByText("OTC · no prescription")).toBeVisible();
    expect(within(facts).getByText("SYN-PPB-0002")).toBeVisible();

    // Price changes are drafted by finance (pricing.manage); the director only approves them.
    expect(screen.queryByRole("link", { name: /Change price/ })).toBeNull();
    // The director can't post adjustments or edit the catalogue.
    expect(screen.queryByRole("link", { name: /Adjust stock/ })).toBeNull();
    expect(screen.queryByRole("link", { name: /Edit product/ })).toBeNull();
    expect(screen.getByRole("region", { name: "Customer price agreements" })).toHaveTextContent(
      "Arrives with the customers module",
    );
  });

  it("keeps the section tab in the URL", async () => {
    await openParacetamol("director");
    await userEvent.click(
      within(screen.getByRole("navigation", { name: "Product sections" })).getByRole("link", {
        name: "Pricing",
      }),
    );
    await waitFor(() => expect(window.location.search).toContain("tab=pricing"));
    expect(screen.queryByRole("table", { name: "Batches in pick order" })).toBeNull();
  });

  it("lets a head of branch set a reorder rule there, in whole units", async () => {
    signInAs("head", "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    await userEvent.click(within(table).getByRole("link", { name: /Amoxicillin/ }));
    expect(await screen.findByRole("link", { name: /Adjust stock/ })).toBeVisible();
    await userEvent.click(
      await screen.findByRole("button", { name: "Set reorder rule at Mombasa branch" }),
    );
    await userEvent.type(screen.getByLabelText("Reorder at (capsule)"), "10");
    await userEvent.type(screen.getByLabelText("Maximum (capsule)"), "5");
    await userEvent.click(screen.getByRole("button", { name: "Save rule" }));
    expect(await screen.findByText("The maximum must be above the reorder level.")).toBeVisible();

    await userEvent.clear(screen.getByLabelText("Maximum (capsule)"));
    await userEvent.type(screen.getByLabelText("Maximum (capsule)"), "50");
    await userEvent.click(screen.getByRole("button", { name: "Save rule" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(
      await screen.findByRole("button", { name: "Change reorder rule at Mombasa branch" }),
    ).toBeVisible();
  });

  it("shows a steward the edit flow and a placeholder where stock needs access", async () => {
    await openParacetamol("steward");
    expect(screen.getByRole("link", { name: /Edit product/ })).toHaveAttribute(
      "href",
      expect.stringMatching(/\/products\/p\/[^/]+\/edit$/),
    );
    expect(screen.getByText(/Stock figures need stock access at a branch/)).toBeVisible();
    expect(screen.getByText("Needs batch access")).toBeVisible();
  });
});
