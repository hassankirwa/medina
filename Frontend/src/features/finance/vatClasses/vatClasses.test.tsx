import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import { createMockSession } from "../../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("VAT classes", () => {
  it("finance proposes a class and the director approves it", async () => {
    const first = signInAs("finance", "/finance/settings/vat-classes");
    const products = await screen.findAllByTestId("unclassified");
    const amox = products.find((p) => p.textContent?.includes("Amoxicillin"));
    if (!amox) throw new Error("no Amoxicillin");
    await userEvent.click(within(amox).getByRole("button", { name: "Propose a class" }));
    const form = within(amox).getByRole("form");
    await userEvent.type(within(form).getByLabelText(/^HS code/), "3004.90");
    await userEvent.type(
      within(form).getByLabelText(/^Why this class/),
      "HS 3004.90, VAT Act First Schedule",
    );
    await userEvent.click(within(form).getByRole("button", { name: "Send for approval" }));

    const row = await screen.findByTestId("vat-class");
    expect(within(row).getByText("Waiting for approval")).toBeVisible();
    // Never one's own: finance may withdraw but not approve.
    expect(within(row).queryByRole("button", { name: "Approve" })).toBeNull();
    expect(within(row).getByRole("button", { name: "Withdraw" })).toBeVisible();
    first.unmount();

    window.sessionStorage.clear();
    signInAs("director", "/finance/settings/vat-classes");
    const waiting = await screen.findByTestId("vat-class");
    await userEvent.click(within(waiting).getByRole("button", { name: "Approve" }));
    expect(await within(waiting).findByText("Approved")).toBeVisible();
  });

  it("shows a month's sales by VAT class", async () => {
    signInAs("finance", "/finance/settings/vat-classes");
    const table = await screen.findByRole("table", { name: "Sales by VAT class" });
    expect(within(table).getByText("Exempt")).toBeVisible();
    expect(within(table).getAllByText("KES 386,000.00")).toHaveLength(2);
  });
});
