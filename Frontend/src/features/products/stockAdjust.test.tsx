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

async function openAdjust() {
  await userEvent.type(await screen.findByLabelText("Find a product to adjust"), "amox");
  const list = await screen.findByRole("list", { name: "Products to adjust" });
  await userEvent.click(within(list).getByRole("link", { name: /Amoxicillin/ }));
  await screen.findByRole("heading", { level: 1, name: "Stock adjustment" });
}

async function chooseBatch(name: RegExp) {
  const select = await screen.findByLabelText("Batch");
  await waitFor(() => expect(within(select).getByRole("option", { name })).toBeInTheDocument());
  await userEvent.selectOptions(select, within(select).getByRole("option", { name }));
}

describe("stock adjustment", () => {
  it("posts a damage write-off and lists it, and the user can reverse it", async () => {
    signInAs("head", "/inventory/adjustments");
    await openAdjust();
    // A head of branch reads no cost (BD-43): the value is for finance.
    expect(screen.getAllByText("Shown to finance only")).toHaveLength(2);
    expect(screen.getByText(/Arrives with uploads/)).toBeVisible();

    await chooseBatch(/SYN-LOT-1 · MSA\.ST/);
    await userEvent.click(screen.getByRole("button", { name: "Increase" }));
    await userEvent.click(screen.getByRole("button", { name: "Increase" }));
    expect(
      screen.getByText((_, el) => el?.tagName === "P" && /^240 → 237/.test(el.textContent ?? "")),
    ).toBeVisible();
    await userEvent.type(screen.getByLabelText("Note"), "Cartons crushed in unloading");
    await userEvent.click(screen.getByRole("button", { name: "Post adjustment" }));

    expect(await screen.findByText(/Posted as #00013/)).toBeVisible();
    const recent = await screen.findByRole("list", { name: "Recent adjustments" });
    await waitFor(() => expect(within(recent).getByText(/#00013/)).toBeVisible());
    expect(within(recent).getAllByText(/by you/).length).toBeGreaterThan(0);

    await userEvent.click(screen.getByRole("link", { name: "All adjustments" }));
    const list = await screen.findByRole("list", { name: "Adjustments" });
    await userEvent.click(within(list).getByRole("button", { name: /#00013/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Reverse" }));
    const post = screen.getByRole("button", { name: "Post reversal" });
    expect(post).toBeDisabled();
    await userEvent.type(screen.getByLabelText("Why reverse it?"), "Wrong batch");
    await userEvent.click(post);
    await waitFor(() =>
      expect(within(list).getByText("Reversed", { selector: ".chip" })).toBeVisible(),
    );
  });

  it("shows cost readers the movement's value at weighted-average cost", async () => {
    signInAs("superadmin", "/inventory/adjustments");
    await openAdjust();
    await chooseBatch(/SYN-LOT-1/);
    const qty = screen.getByLabelText(/Quantity/);
    await userEvent.clear(qty);
    await userEvent.type(qty, "3");
    // 3 capsules × 6.10 average cost, taken off: shown in the batch box and the summary.
    await waitFor(() => expect(screen.getAllByText("− KES 18.30")).toHaveLength(2));
  });

  it("shows the API's refusal to add to an expired batch", async () => {
    signInAs("head", "/inventory/adjustments");
    await openAdjust();
    await userEvent.click(screen.getByRole("radio", { name: /Found stock/ }));
    await chooseBatch(/SYN-LOT-0/);
    expect(screen.getByText(/has expired, so the API won/)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Post adjustment" }));
    expect(await screen.findByText(/stock can't be added to its available stock/)).toBeVisible();
  });

  it("won't take more than the batch holds", async () => {
    signInAs("head", "/inventory/adjustments");
    await openAdjust();
    await chooseBatch(/SYN-LOT-0/);
    const qty = screen.getByLabelText(/Quantity/);
    await userEvent.clear(qty);
    await userEvent.type(qty, "31");
    expect(screen.getByRole("button", { name: "Post adjustment" })).toBeDisabled();
    expect(screen.getByText("That is more than the batch holds.")).toBeVisible();
  });

  it("lets people who only read stock see adjustments but not post them", async () => {
    signInAs("director", "/inventory/adjustments");
    expect(
      await screen.findByRole("heading", { level: 1, name: "Stock adjustments" }),
    ).toBeVisible();
    expect(screen.queryByLabelText("Find a product to adjust")).toBeNull();
  });

  it("keeps adjustments from people without stock access", async () => {
    signInAs("admin", "/inventory/adjustments");
    // No stock read and no transfer rights: the whole Inventory module is closed.
    expect(await screen.findByRole("heading", { name: "No access to Inventory" })).toBeVisible();
  });
});
