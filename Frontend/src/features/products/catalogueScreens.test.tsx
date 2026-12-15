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
    expect(screen.getByText(/Showing 1–5 of 5 products/)).toBeVisible();
    expect(screen.getByText(/Prices are the wholesale list per unit/)).toBeVisible();
  });

  it("shows cost readers the wholesale price, cost, margin with its flag, and stock value", async () => {
    signInAs("director", "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    expect(within(table).getByRole("columnheader", { name: "Cost" })).toBeVisible();
    const para = row(table, /Paracetamol/);
    expect(within(para).getByText("KES 320.00")).toBeVisible();
    expect(within(para).getByText("/box")).toBeVisible();
    expect(within(para).getByText("KES 248.00")).toBeVisible();
    await waitFor(() => expect(within(para).getByText("22.5%")).toBeVisible());
    // 360.00 on a cost of 330.00 is an 8.33% margin, under the 15% threshold.
    const metro = row(table, /Metronidazole/);
    await waitFor(() =>
      expect(within(metro).getByRole("img", { name: "Under the margin threshold" })).toBeVisible(),
    );
    expect(within(metro).getByText(/8\.33%/)).toBeVisible();
    // Salbutamol is priced but has no cost yet.
    expect(within(row(table, /Salbutamol/)).getByText("KES 640.00")).toBeVisible();
    await waitFor(() => expect(screen.getByText(/margins under 15% are flagged/)).toBeVisible());

    const summary = screen.getByRole("list", { name: "Summary" });
    // 1,300 capsules × 6.10 + 2,570 tablets × 2.48 + 30 tablets × 3.30.
    await waitFor(() => expect(within(summary).getByText("KES 14,402.60")).toBeVisible());
    expect(within(summary).getByText(/1 SKU has no cost yet/)).toBeVisible();
  });

  it("shows those who quote prices but never cost or margin", async () => {
    signInAs("head", "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    expect(within(table).getByRole("columnheader", { name: "Wholesale" })).toBeVisible();
    expect(within(table).queryByRole("columnheader", { name: "Cost" })).toBeNull();
    expect(within(table).queryByRole("columnheader", { name: "Margin" })).toBeNull();
    expect(within(row(table, /Paracetamol/)).getByText("KES 320.00")).toBeVisible();
    expect(within(table).queryByText("KES 248.00")).toBeNull();
    const summary = screen.getByRole("list", { name: "Summary" });
    expect(await within(summary).findByText("Needs pricing access (finance)")).toBeVisible();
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

  it("shows catalogue editors without stock access honest placeholders and the inactive tab", async () => {
    // The admin works organization-wide only: no branch, so no stock access.
    signInAs("admin", "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    expect(within(table).getByText(/Stock \(no access\)/)).toBeVisible();
    expect(screen.getAllByText("Needs stock access").length).toBeGreaterThan(0);
    expect(screen.queryByRole("radio", { name: /Low stock/ })).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Location" })).toBeNull();
    // The catalogue tools stay reachable from the module.
    const tools = screen.getByRole("navigation", { name: "Catalogue tools" });
    expect(within(tools).getByRole("link", { name: "Review queue" })).toBeVisible();
    expect(within(tools).getByRole("link", { name: "Import" })).toBeVisible();

    await userEvent.click(screen.getByRole("radio", { name: /Inactive/ }));
    expect(await screen.findByRole("link", { name: /Chloroquine/ })).toBeVisible();
  });

  it("shows catalogue editors without pricing rights no price (BD-43)", async () => {
    signInAs("buyer", "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    expect(within(table).queryByRole("columnheader", { name: "Wholesale" })).toBeNull();
  });

  it("shows the module's sections, with placeholders for later modules", async () => {
    signInAs("director", "/products/price-lists");
    expect(await screen.findByRole("heading", { level: 1, name: "Price lists" })).toBeVisible();
    const nav = screen.getByRole("navigation", { name: "Products sections" });
    expect(within(nav).getByRole("link", { name: "Price lists" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    // Stock lives in Inventory now (plan `inventory-module`).
    expect(within(nav).queryByRole("link", { name: "Batches & expiry" })).toBeNull();
    expect(within(nav).queryByRole("link", { name: "Transfers" })).toBeNull();
    await userEvent.click(within(nav).getByRole("link", { name: "Categories & units" }));
    expect(await screen.findByText("Arrives with catalogue settings")).toBeVisible();
  });
});

describe("product detail", () => {
  async function openParacetamol(persona: string) {
    signInAs(persona, "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    await userEvent.click(within(table).getByRole("link", { name: /Paracetamol/ }));
    return screen.findByRole("heading", { level: 1, name: /Paracetamol \(synthetic\)/ });
  }

  it("shows a stock card per branch, units and facts, and opens the stock in Inventory", async () => {
    await openParacetamol("director");
    const card = await screen.findByRole("list", { name: /Stock of .*/ });
    expect(within(card).getByText("Mombasa branch")).toBeVisible();
    expect(within(card).getByText(/Below reorder level/)).toBeVisible();
    await userEvent.click(screen.getByRole("link", { name: "View stock in Inventory →" }));
    expect(await screen.findByRole("navigation", { name: "Inventory sections" })).toBeVisible();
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
  });

  it("shows units, facts and the director's actions on the product detail", async () => {
    await openParacetamol("director");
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

  it("shows finance the costs, prices with markup and margin, and the way to change them", async () => {
    await openParacetamol("finance");
    const summary = screen.getByRole("list", { name: "Summary" });
    await waitFor(() => expect(within(summary).getByText("KES 320.00")).toBeVisible());
    expect(within(summary).getByText(/margin on cost KES 248\.00/)).toBeVisible();

    const panel = screen.getByRole("region", { name: "Pricing" });
    await waitFor(() => expect(within(panel).getByText(/Last receipt cost/)).toBeVisible());
    expect(within(panel).getByText(/GRN-00202/)).toBeVisible();
    expect(within(panel).getByText("KES 250.00")).toBeVisible();
    expect(within(panel).getByText("Weighted-average cost")).toBeVisible();
    expect(within(panel).getByText("KES 248.00")).toBeVisible();
    expect(within(panel).getByText("Wholesale (per box)")).toBeVisible();
    expect(within(panel).getByText(/markup 29\.03%/)).toBeVisible();
    expect(within(panel).getByText("Retail (per strip)")).toBeVisible();
    expect(within(panel).getByText("KES 40.00")).toBeVisible();
    expect(within(panel).getByText(/Wholesale \(per box\) from/)).toBeVisible();

    const change = screen.getByRole("link", { name: /Change price/ });
    expect(change.getAttribute("href")).toMatch(/^\/products\/p\/[^/]+\/price-change\/new$/);
    expect(within(panel).getByRole("link", { name: "Change →" })).toBeVisible();
    // Customer agreements wait for the customers module.
    expect(screen.getByRole("region", { name: "Customer price agreements" })).toHaveTextContent(
      "Arrives with the customers module",
    );
  });

  it("lists prices in force, scheduled and their history on the Pricing tab", async () => {
    await openParacetamol("finance");
    await userEvent.click(
      within(screen.getByRole("navigation", { name: "Product sections" })).getByRole("link", {
        name: "Pricing",
      }),
    );
    const table = await screen.findByRole("table", { name: /Prices of SKU-000101, as of/ });
    expect(within(table).getByText("Scheduled")).toBeVisible();
    expect(within(table).getByText("KES 330.00")).toBeVisible();
    expect(within(table).getByRole("columnheader", { name: "Margin" })).toBeVisible();
    // Minimum is the branch cost (248.00 × 1.02 = 252.96) plus the 10% branch selling
    // markup: 278.26 (BD-44).
    expect(within(table).getAllByText("KES 278.26").length).toBeGreaterThan(0);
    // Every site: Mombasa sells a box at its own 290.00, Kisumu at the organization's 320.00.
    const sites = await screen.findByRole("table", { name: /Prices of SKU-000101 by branch/ });
    const row = (name: RegExp) =>
      within(sites)
        .getAllByRole("row")
        .filter((r) => name.test(r.textContent ?? ""));
    expect(row(/Mombasa branch.*Wholesale per box/)[0]).toHaveTextContent(
      /KES 290\.00\s*Branch price\s*KES 252\.96\s*transfer price\s*KES 278\.26/,
    );
    expect(row(/Kisumu branch.*Wholesale per box/)[0]).toHaveTextContent(
      /KES 320\.00\s*Organization list/,
    );
    const history = await screen.findByRole("list", { name: "Price history of SKU-000101" });
    expect(within(history).getByText("KES 300.00")).toBeVisible();
    expect(within(history).getAllByText(/approved by Grace Wanjiku/).length).toBeGreaterThan(1);

    await userEvent.click(
      within(screen.getByRole("navigation", { name: "Product sections" })).getByRole("link", {
        name: "Suppliers",
      }),
    );
    const suppliers = await screen.findByRole("region", { name: "Suppliers" });
    await waitFor(() => expect(within(suppliers).getByText(/GRN-00202/)).toBeVisible());
  });

  it("shows those who quote the prices, never the cost or margin", async () => {
    signInAs("head", "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    await userEvent.click(within(table).getByRole("link", { name: /Paracetamol/ }));
    const panel = await screen.findByRole("region", { name: "Pricing" });
    await waitFor(() => expect(within(panel).getByText("Wholesale (per box)")).toBeVisible());
    expect(within(panel).queryByText(/Last receipt cost/)).toBeNull();
    expect(within(panel).queryByText(/markup/)).toBeNull();
    expect(
      within(screen.getByRole("list", { name: "Summary" })).getByText("per box · excl. VAT"),
    ).toBeVisible();
    expect(screen.queryByRole("link", { name: /Change price/ })).toBeNull();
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
    // Reorder rules are kept with the stock, in Inventory.
    await userEvent.click(await screen.findByRole("link", { name: "View stock in Inventory →" }));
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

  it("shows a catalogue editor the edit flow and a placeholder where stock needs access", async () => {
    await openParacetamol("admin");
    expect(screen.getByRole("link", { name: /Edit product/ })).toHaveAttribute(
      "href",
      expect.stringMatching(/\/products\/p\/[^/]+\/edit$/),
    );
    expect(screen.getByText(/Stock figures need stock access at a branch/)).toBeVisible();
    expect(screen.getByText("Needs batch access")).toBeVisible();
  });
});
