import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("inventory module", () => {
  it("opens from its workspace tile and shows the overview figures", async () => {
    signInAs("director", "/workspace");
    await userEvent.click(await screen.findByRole("link", { name: /Inventory/ }));
    expect(await screen.findByRole("heading", { level: 1, name: "Inventory" })).toBeVisible();
    const nav = screen.getByRole("navigation", { name: "Inventory sections" });
    expect(within(nav).getByRole("link", { name: "Overview" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    for (const tab of ["Stock on hand", "Batches & expiry", "Movements", "Transfers"]) {
      expect(within(nav).getByRole("link", { name: tab })).toBeVisible();
    }
    const figures = await screen.findByRole("list", { name: "Stock figures" });
    expect(within(figures).getByRole("link", { name: /Below reorder level\s*\d/ })).toBeVisible();
    expect(screen.getByRole("region", { name: "Needs attention" })).toBeVisible();
    expect(screen.getByRole("region", { name: "Transfers" })).toBeVisible();
  });

  it("links a figure card to the filtered stock list", async () => {
    signInAs("director", "/inventory");
    const figures = await screen.findByRole("list", { name: "Stock figures" });
    await userEvent.click(within(figures).getByRole("link", { name: /Below reorder level/ }));
    expect(await screen.findByRole("heading", { level: 1, name: "Stock on hand" })).toBeVisible();
    expect(screen.getByRole("combobox", { name: "Status" })).toHaveValue("below_reorder");
    const table = await screen.findByRole("table", { name: "Stock on hand by product" });
    expect(within(table).getAllByText("Low stock").length).toBeGreaterThan(0);
    expect(within(table).queryByText("In stock")).toBeNull();
  });

  it("opens a product's stock from the list", async () => {
    signInAs("director", "/inventory/stock?q=para");
    const table = await screen.findByRole("table", { name: "Stock on hand by product" });
    await userEvent.click(within(table).getByRole("link", { name: /Paracetamol/ }));
    expect(
      await screen.findByRole("heading", { level: 1, name: /Paracetamol \(synthetic\)/ }),
    ).toBeVisible();
    expect(await screen.findByRole("table", { name: /Stock of .* by branch/ })).toBeVisible();
    expect(await screen.findByRole("table", { name: "Batches in pick order" })).toBeVisible();
    expect(await screen.findByRole("list", { name: "Movements" })).toBeVisible();
  });

  it("lists movements at a branch and opens a posting", async () => {
    signInAs("head", "/inventory/movements");
    expect(await screen.findByRole("heading", { level: 1, name: "Stock movements" })).toBeVisible();
    const feed = await screen.findByRole("region", { name: "Movements" });
    const first = within(feed).getAllByRole("button", { name: /^#\d{5}$/ })[0]!;
    await userEvent.click(first);
    const drawer = await screen.findByRole("dialog", { name: /Posting #\d{5}/ });
    expect(await within(drawer).findByRole("list", { name: "Lines" })).toBeVisible();
  });

  it("filters movements by kind in the URL", async () => {
    signInAs("head", "/inventory/movements?kind=adjustment");
    expect(await screen.findByRole("combobox", { name: "Kind" })).toHaveValue("adjustment");
    const feed = await screen.findByRole("region", { name: "Movements" });
    expect(within(feed).queryByText("Goods received")).toBeNull();
  });

  it("sends old Products stock links to Inventory", async () => {
    signInAs("director", "/products/batches?view=quarantine");
    expect(
      await screen.findByRole("heading", { level: 1, name: "Batches & expiry" }),
    ).toBeVisible();
    expect(window.location.pathname).toBe("/inventory/batches");
    expect(window.location.search).toContain("view=quarantine");
  });

  it("refuses someone with neither stock nor transfer rights", async () => {
    signInAs("supervisor", "/inventory");
    expect(await screen.findByRole("heading", { name: "No access to Inventory" })).toBeVisible();
  });
});
