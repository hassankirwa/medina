import { render, screen, within } from "@testing-library/react";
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
    signInAs("director", "/products/batches");
    expect(
      await screen.findByRole("heading", { level: 1, name: "Batches & expiry" }),
    ).toBeVisible();
    const counts = screen.getByRole("region", { name: "Batch counts" });
    expect(
      await within(counts).findByRole("button", {
        name: /Expired: blocked from sale\s*1\s*batch$/,
      }),
    ).toBeVisible();
    expect(within(counts).getByRole("button", { name: /1–30 days\s*2\s*batches/ })).toBeVisible();
    expect(within(counts).getByRole("button", { name: /31–90 days\s*3\s*batches/ })).toBeVisible();

    const table = await screen.findByRole("table", { name: /All short-dated/ });
    expect(within(table).getByText("SYN-EXP-01")).toBeVisible();
    expect(within(table).getAllByText("SYN-ORS-12")).toHaveLength(2);
    expect(within(table).queryByText("SYN-LOT-9")).toBeNull();
    expect(within(table).getByRole("link", { name: /Take off the shelf/ })).toHaveAttribute(
      "href",
      expect.stringMatching(/\/products\/p\/.+\/adjust$/),
    );

    expect(screen.getByRole("heading", { name: "Rules in force" })).toBeVisible();
    expect(screen.getByText(/Not enforced yet:/)).toBeVisible();
    expect(screen.getByRole("region", { name: "Value at cost" })).toHaveTextContent(
      "Arrives with pricing (phase 2)",
    );
    expect(await screen.findByRole("list", { name: "Quantity expiring by month" })).toBeVisible();
  });

  it("holds the filter in the URL", async () => {
    signInAs("director", "/products/batches?view=quarantine");
    const table = await screen.findByRole("table", { name: /Quarantine/ });
    expect(within(table).getByText("SYN-QA-02")).toBeVisible();
    expect(within(table).queryByText("SYN-ORS-12")).toBeNull();

    await userEvent.click(screen.getByRole("link", { name: "Expired" }));
    const expired = await screen.findByRole("table", { name: /Expired/ });
    expect(await within(expired).findByText("SYN-EXP-01")).toBeVisible();
    expect(window.location.search).toContain("view=expired");
  });

  it("keeps lots from users without batch access", async () => {
    signInAs("buyer", "/products/batches");
    expect(
      await screen.findByRole("heading", { name: "No access to batches and expiry" }),
    ).toBeVisible();
  });
});

describe("mobile lookup", () => {
  beforeEach(() => window.sessionStorage.removeItem("medina.products.lookup.recent"));

  it("finds a product, shows stock by branch and the batch to pick first", async () => {
    signInAs("head", "/products/lookup?q=amox");
    await userEvent.click(
      await screen.findByRole("link", { name: /Amoxicillin \(synthetic\) 500 mg capsule/ }),
    );
    const card = await screen.findByRole("article", {
      name: /Amoxicillin \(synthetic\) 500 mg capsule/,
    });
    const stock = await within(card).findByRole("list", { name: "Stock by branch" });
    expect(stock).toHaveTextContent(/Mombasa branch · low\s*400\s*available · 432 on hand/);
    expect(await within(card).findByText(/SYN-ORS-12 · exp/)).toBeVisible();
    expect(within(card).getByText("Arrives with pricing (phase 2)")).toBeVisible();

    const actions = screen.getByRole("region", { name: "Actions" });
    expect(within(actions).getByRole("link", { name: "Adjust" })).toHaveAttribute(
      "href",
      expect.stringMatching(/\/adjust$/),
    );
    expect(within(actions).getByRole("button", { name: /Count/ })).toBeDisabled();
    expect(within(actions).getByRole("button", { name: /Transfer/ })).toBeDisabled();

    await userEvent.click(screen.getByRole("link", { name: "Back to results" }));
    const recent = await screen.findByRole("region", { name: "Recently viewed" });
    expect(within(recent).getByRole("link", { name: /Amoxicillin/ })).toBeVisible();
  });

  it("explains the barcode scan placeholder", async () => {
    signInAs("head", "/products/lookup");
    await userEvent.click(await screen.findByRole("button", { name: /Scan barcode/ }));
    expect(screen.getByRole("status")).toHaveTextContent(/arrives with the scanner app/);
  });
});
