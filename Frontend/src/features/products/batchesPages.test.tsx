import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("batches and expiry", () => {
  it("counts batches by expiry window and lists the short-dated ones", async () => {
    signInAs("director", "/inventory/batches");
    expect(
      await screen.findByRole("heading", { level: 1, name: "Batches & expiry" }),
    ).toBeVisible();
    const counts = screen.getByRole("region", { name: "Batch counts" });
    expect(
      await within(counts).findByRole("button", {
        name: /Expired: blocked from sale\s*1\s*batch\b/,
      }),
    ).toBeVisible();
    expect(within(counts).getByRole("button", { name: /1–30 days\s*1\s*batch\b/ })).toBeVisible();
    expect(within(counts).getByRole("button", { name: /31–90 days\s*2\s*batches/ })).toBeVisible();

    const table = await screen.findByRole("table", { name: /All short-dated/ });
    expect(within(table).getByText("SYN-MT-2310")).toBeVisible();
    expect(within(table).getAllByText("SYN-PA-2406")).toHaveLength(2);
    expect(within(table).queryByText("SYN-SB-2502")).toBeNull();
    expect(within(table).getByRole("link", { name: /Take off the shelf/ })).toHaveAttribute(
      "href",
      expect.stringMatching(/\/inventory\/p\/.+\/adjust\?branch=.+&sku=/),
    );

    expect(screen.getByRole("heading", { name: "Rules in force" })).toBeVisible();
    expect(screen.getByText(/Not enforced yet:/)).toBeVisible();
    // The director approves prices, so reads value at cost (BD-43).
    const value = screen.getByRole("region", { name: "Value at cost" });
    await waitFor(() => expect(value).toHaveTextContent(/All stock on hand\s*KES 14,402\.60/));
    // Metronidazole SYN-MT-2310: 30 tablets × 3.30.
    expect(value).toHaveTextContent(/Expired\s*KES 99\.00/);
    expect(value).toHaveTextContent(/1 SKU holds stock with no cost yet/);
    expect(within(counts).getByRole("button", { name: /Expired: blocked/ })).toHaveTextContent(
      "KES 99.00 at cost",
    );
    const metro = within(table).getByText("SYN-MT-2310").closest("tr") as HTMLElement;
    expect(within(metro).getByText("KES 99.00")).toBeVisible();
    // Salbutamol was received before costing.
    const salbu = within(table).getByText("SYN-SB-2501").closest("tr") as HTMLElement;
    expect(within(salbu).getByText("No cost")).toBeVisible();
    expect(await screen.findByRole("list", { name: "Quantity expiring by month" })).toBeVisible();
  });

  it("holds the filter in the URL", async () => {
    signInAs("director", "/inventory/batches?view=quarantine");
    const table = await screen.findByRole("table", { name: /Quarantine/ });
    expect(within(table).getByText("SYN-LOT-2")).toBeVisible();
    expect(within(table).queryByText("SYN-PA-2406")).toBeNull();

    await userEvent.click(screen.getByRole("link", { name: "Expired" }));
    const expired = await screen.findByRole("table", { name: /Expired/ });
    expect(await within(expired).findByText("SYN-MT-2310")).toBeVisible();
    expect(window.location.search).toContain("view=expired");
  });

  it("keeps value at cost from those who don't read cost", async () => {
    signInAs("verifier", "/inventory/batches");
    const table = await screen.findByRole("table", { name: /All short-dated/ });
    expect(within(table).queryByRole("columnheader", { name: "Value (cost)" })).toBeNull();
    expect(screen.getByRole("region", { name: "Value at cost" })).toHaveTextContent(
      "finance and price approvers only",
    );
  });

  it("keeps lots from users without batch access", async () => {
    signInAs("buyer", "/inventory/batches");
    expect(
      await screen.findByRole("heading", { name: "No access to batches and expiry" }),
    ).toBeVisible();
  });
});

describe("mobile lookup", () => {
  beforeEach(() => window.sessionStorage.removeItem("medina.products.lookup.recent"));

  it("finds a product, shows stock by branch and the batch to pick first", async () => {
    signInAs("head", "/inventory/lookup?q=parac");
    await userEvent.click(
      await screen.findByRole("link", { name: /Paracetamol \(synthetic\) 500 mg tablet/ }),
    );
    const card = await screen.findByRole("article", {
      name: /Paracetamol \(synthetic\) 500 mg tablet/,
    });
    const stock = await within(card).findByRole("list", { name: "Stock by branch" });
    expect(stock).toHaveTextContent(/Mombasa branch · low\s*150\s*available/);
    expect(await within(card).findByText(/SYN-PA-2406 · exp/)).toBeVisible();
    // A head of branch quotes prices at the working branch: Mombasa's own wholesale price
    // (BD-44), not the organization's 320.00, excl. VAT.
    expect(await within(card).findByText("KES 290.00")).toBeVisible();
    expect(within(card).getByText("Mombasa branch price")).toBeVisible();
    expect(within(card).getByText("/ box, excl. VAT")).toBeVisible();

    const actions = screen.getByRole("region", { name: "Actions" });
    expect(within(actions).getByRole("link", { name: "Adjust" })).toHaveAttribute(
      "href",
      expect.stringMatching(/\/adjust$/),
    );
    // Stock take: a head of branch starts a count of this product.
    expect(within(actions).getByRole("link", { name: "Count" })).toHaveAttribute(
      "href",
      expect.stringMatching(/\/inventory\/stock-take\/new\?product=/),
    );
    expect(within(actions).getByRole("link", { name: "Transfer" })).toHaveAttribute(
      "href",
      expect.stringMatching(/\/inventory\/transfers\/new\?sku=/),
    );

    await userEvent.click(screen.getByRole("link", { name: "Back to results" }));
    const recent = await screen.findByRole("region", { name: "Recently viewed" });
    expect(within(recent).getByRole("link", { name: /Paracetamol/ })).toBeVisible();
  });

  it("explains the barcode scan placeholder", async () => {
    signInAs("head", "/inventory/lookup");
    await userEvent.click(await screen.findByRole("button", { name: /Scan barcode/ }));
    expect(screen.getByRole("status")).toHaveTextContent(/arrives with the scanner app/);
  });
});
