import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

/** Sign in as someone else in the same mock world (state is kept within a test). */
function switchTo(persona: string, path: string) {
  cleanup();
  return signInAs(persona, path);
}

async function openRequest(number: string) {
  const list = await screen.findByRole("list", { name: "Price change requests" });
  await userEvent.click(within(list).getByRole("link", { name: new RegExp(number) }));
  return screen.findByRole("heading", { level: 1, name: "Price change request" });
}

function row(list: HTMLElement, label: RegExp) {
  return within(list).getByText(label).closest("li") as HTMLElement;
}

describe("price change request", () => {
  it("finance drafts and submits a change from the product page, and can't approve it", async () => {
    signInAs("finance", "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    await userEvent.click(within(table).getByRole("link", { name: /Paracetamol/ }));
    await userEvent.click(await screen.findByRole("link", { name: /Change price/ }));
    await screen.findByRole("heading", { level: 1, name: "Price change request" });

    // Cost readers see the weighted-average cost and margins.
    expect(await screen.findByText("Average cost per tablet")).toBeVisible();
    const prices = screen.getByRole("list", { name: "Prices" });
    const box = row(prices, /Wholesale · per box/);
    expect(within(box).getByText("320.00")).toBeVisible();

    // Nothing typed: the form names every missing field.
    await userEvent.click(screen.getByRole("button", { name: "Submit for approval" }));
    expect(await screen.findByText("Enter at least one new price.")).toBeVisible();
    expect(screen.getByText("Say why the price changes.")).toBeVisible();

    await userEvent.type(screen.getByLabelText(/Wholesale · per box/), "335.5");
    // Rounded half up to whole shillings, as the approved setting says.
    expect(within(box).getByText("Rounds to 336.00")).toBeVisible();
    expect(within(box).getByText("+5.0%")).toBeVisible();
    expect(box).toHaveTextContent("22.5% → 26.2%"); // margin now → new
    await userEvent.type(screen.getByLabelText("Reason"), "Supplier cost increase");
    await userEvent.click(screen.getByRole("button", { name: "Submit for approval" }));

    await screen.findByText("PCR-00006", { selector: ".chip" });
    expect(await screen.findByText("Awaiting approval", { selector: ".chip" })).toBeVisible();
    const timeline = screen.getByRole("list", { name: "Approval timeline" });
    expect(within(timeline).getByText("Requested by you")).toBeVisible();
    // Finance holds pricing.approve too, but never decides their own request.
    expect(screen.getByRole("button", { name: "Approve price change" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Reject" })).toBeDisabled();
    expect(screen.getByText(/You drafted, edited or submitted this price change/)).toBeVisible();
    expect(screen.getByRole("region", { name: "Who is affected" })).toHaveTextContent(
      "Arrives with Customers / Sales",
    );
  }, 15_000);

  it("the director approves a pending change; a reject needs a comment", async () => {
    signInAs("director", "/products/price-lists");
    await openRequest("PCR-00004");
    const prices = screen.getByRole("list", { name: "Prices" });
    expect(within(row(prices, /Wholesale · per box/)).getByText("336.00")).toBeVisible();
    expect(within(row(prices, /Wholesale · per box/)).getByText("+5.0%")).toBeVisible();

    await userEvent.click(screen.getByRole("button", { name: "Reject" }));
    expect(await screen.findByText("Say why you reject it.")).toBeVisible();

    await userEvent.type(screen.getByLabelText("Approver comment"), "Agreed with supplier terms");
    await userEvent.click(screen.getByRole("button", { name: "Approve price change" }));
    expect(await screen.findByText("Approved · scheduled", { selector: ".chip" })).toBeVisible();
    const timeline = screen.getByRole("list", { name: "Approval timeline" });
    expect(within(timeline).getByText("“Agreed with supplier terms”")).toBeVisible();
    // The new price is in the history, scheduled ahead of the one in force.
    const history = screen.getByRole("list", { name: "Price history" });
    await waitFor(() => expect(within(history).getAllByRole("listitem")).toHaveLength(3));
  });

  it("a price under the minimum markup needs the override and a reason", async () => {
    signInAs("finance", "/products/price-lists?status=draft");
    await openRequest("PCR-00005");
    await userEvent.click(screen.getByRole("button", { name: "Submit for approval" }));
    expect(await screen.findByText("Awaiting approval", { selector: ".chip" })).toBeVisible();

    switchTo("director", "/products/price-lists");
    await openRequest("PCR-00005");
    expect(await screen.findByText(/A price is under the minimum 10% markup/)).toBeVisible();
    expect(screen.getByText(/Wholesale · per box: 330.00 \(minimum 346.50\)/)).toBeVisible();
    const approve = screen.getByRole("button", { name: "Approve price change" });
    expect(approve).toBeDisabled();
    await userEvent.click(screen.getByRole("checkbox", { name: /Approve below the minimum/ }));
    await userEvent.click(approve);
    expect(await screen.findByText("Say why you approve below the minimum.")).toBeVisible();
    await userEvent.type(screen.getByLabelText(/Approver comment/), "Clearing slow stock");
    await userEvent.click(approve);
    expect(await screen.findByText(/Approved below the minimum markup/)).toBeVisible();
  });
});

describe("price lists", () => {
  it("lists changes by status and the current price list with cost for finance", async () => {
    signInAs("finance", "/products/price-lists");
    await screen.findByRole("heading", { level: 1, name: "Price lists" });
    const changes = await screen.findByRole("list", { name: "Price change requests" });
    expect(within(changes).getByText("PCR-00004")).toBeVisible();
    expect(within(changes).queryByText("PCR-00005")).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
    await waitFor(() =>
      expect(
        within(screen.getByRole("list", { name: "Price change requests" })).getByText("PCR-00005"),
      ).toBeVisible(),
    );

    const list = await screen.findByRole("list", { name: "Price list" });
    const para = within(list)
      .getByText(/Paracetamol/)
      .closest("li") as HTMLElement;
    await waitFor(() => expect(within(para).getByText("per box")).toBeVisible());
    expect(within(para).getByText("320.00")).toBeVisible();
    expect(within(para).getByText("380.00")).toBeVisible();
    expect(within(para).getByText("248.00")).toBeVisible(); // cost of a box
    expect(within(para).getByText("40.00")).toBeVisible(); // retail per strip
  });

  it("a branch head reads prices at the branch without cost or requests", async () => {
    signInAs("head", "/products/price-lists");
    await screen.findByRole("heading", { level: 1, name: "Price lists" });
    const list = await screen.findByRole("list", { name: "Price list" });
    const para = within(list)
      .getByText(/Paracetamol/)
      .closest("li") as HTMLElement;
    await waitFor(() => expect(within(para).getByText("320.00")).toBeVisible());
    expect(within(para).queryByText("248.00")).toBeNull();
    expect(screen.queryByRole("list", { name: "Price change requests" })).toBeNull();
    expect(screen.queryByRole("link", { name: /Pricing settings/ })).toBeNull();
  });

  it("someone without pricing access is told so", async () => {
    signInAs("warehouse", "/products/price-lists");
    await waitFor(() => expect(screen.getByText("No access to price lists")).toBeVisible());
  });
});

describe("pricing settings", () => {
  it("finance proposes, never approves their own; the director approves", async () => {
    signInAs("finance", "/products/price-lists/settings");
    await screen.findByRole("heading", { level: 1, name: "Pricing settings" });
    const inForce = await screen.findByRole("region", { name: "In force" });
    expect(within(inForce).getByText("10%")).toBeVisible();

    const form = screen.getByRole("region", { name: "Propose a change" });
    const selling = within(form).getByLabelText(/Minimum markup, branch selling/);
    await userEvent.clear(selling);
    await userEvent.type(selling, "12.5");
    await userEvent.click(within(form).getByRole("button", { name: "Submit for approval" }));
    expect(await within(form).findByText("Say why the settings change.")).toBeVisible();
    await userEvent.type(within(form).getByLabelText("Comment"), "Cover rising freight");
    await userEvent.click(within(form).getByRole("button", { name: "Submit for approval" }));

    const pending = await screen.findByRole("region", { name: /Proposed change/ });
    expect(await within(pending).findByText("Awaiting approval")).toBeVisible();
    expect(within(pending).getByText("12.5%")).toBeVisible();
    expect(within(pending).getByRole("button", { name: "Approve settings" })).toBeDisabled();
    expect(
      within(pending).getByText(/You drafted, edited or submitted this pricing proposal/),
    ).toBeVisible();

    switchTo("director", "/products/price-lists/settings");
    const decide = await screen.findByRole("region", { name: /Proposed change/ });
    await userEvent.click(within(decide).getByRole("button", { name: "Approve settings" }));
    await waitFor(() =>
      expect(
        within(screen.getByRole("region", { name: "In force" })).getByText("12.5%"),
      ).toBeVisible(),
    );
    const history = screen.getByRole("list", { name: "Pricing settings history" });
    expect(within(history).getByText("Version 2")).toBeVisible();
    // Directors approve but don't propose.
    expect(screen.queryByRole("region", { name: "Propose a change" })).toBeNull();
  });
});
