import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import { createMockSession } from "../../../mocks/mockSession";
import { refundCustomers } from "../../../mocks/refunds";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

const type = async (label: string, text: string) =>
  userEvent.type(await screen.findByLabelText(label), text);
const press = async (name: string) => userEvent.click(await screen.findByRole("button", { name }));
/** The seller works at two branches and picks one first. */
async function signInSeller(path: string) {
  const view = signInAs("agent", path);
  await userEvent.click(await screen.findByRole("radio", { name: /Nairobi HQ/ }));
  return view;
}
const ask = (customer: string) => `/finance/refunds/new?customer=${customer}`;

describe("asking for a refund", () => {
  it("offers only confirmed, unheld money and says why the rest can't go back", async () => {
    await signInSeller(ask(refundCustomers().clear.id));
    const from = await screen.findByLabelText("Payment to refund");
    expect(within(from).getAllByRole("option")).toHaveLength(1);
    // 5,000 less the two refunds already asked for.
    expect(within(from).getByRole("option")).toHaveTextContent(/RCP-2026-00901.*3,400\.00/);
    expect(screen.getByText(/RCP-2026-00902.*not confirmed yet/)).toBeVisible();
    expect(screen.getByText(/RCP-2026-00903.*held for an order/)).toBeVisible();

    await type("Amount to refund, KES", "4000");
    await type("Why is it refunded?", "Paid twice");
    await press("Ask for the refund");
    expect(await screen.findByText(/Some of this money is held/)).toBeVisible();

    await userEvent.clear(screen.getByLabelText("Amount to refund, KES"));
    await type("Amount to refund, KES", "500");
    await press("Ask for the refund");
    expect(await screen.findByText("Waiting for finance to prepare it.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Withdraw" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Refuse" })).toBeNull();
  });

  it("shows unpaid invoices first, and needs a reason to refund anyway", async () => {
    await signInSeller(ask(refundCustomers().owing.id));
    const alert = await screen.findByRole("alert", { name: "Unpaid invoices" });
    expect(alert).toHaveTextContent("This customer still owes KES 1,200.00");
    expect(alert).toHaveTextContent("INV-2026-00077");
    await type("Amount to refund, KES", "500");
    await type("Why is it refunded?", "Order cancelled");
    await press("Ask for the refund");
    expect(await screen.findByText(/use the money there, or say why/)).toBeVisible();
    await type("Why not use it on the unpaid invoices?", "Disputed invoice");
    await press("Ask for the refund");
    // Paid in cash and small: the head of branch decides it.
    expect(await screen.findByText("Waiting for the head of branch to approve it.")).toBeVisible();
    expect(screen.getByText("Disputed invoice")).toBeVisible();
  });

  it("offers finance to use the money on the invoices instead", async () => {
    signInAs("finance", ask(refundCustomers().owing.id));
    expect(
      await screen.findByRole("link", { name: "Use it on the invoices instead" }),
    ).toHaveAttribute("href", expect.stringContaining("/finance/payments?payment="));
  });
});

const open = async (persona: string, code: string) => {
  const view = signInAs(persona, "/finance/refunds?show=all");
  await userEvent.click(await screen.findByRole("link", { name: code }));
  await screen.findByRole("region", { name: "Next step" });
  return view;
};

describe("a refund's steps", () => {
  it("goes from finance to the director and back; the preparer never approves", async () => {
    let view = await open("finance", "RFD-2026-00001");
    await press("Send to the director");
    expect(await screen.findByText("Waiting for the director to approve it.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
    view.unmount();

    view = await open("director", "RFD-2026-00001");
    expect(screen.queryByRole("button", { name: "It was sent" })).toBeNull();
    await press("Approve");
    expect(await screen.findByText("Waiting for finance to send it.")).toBeVisible();
    view.unmount();

    await open("finance", "RFD-2026-00001");
    await type("M-Pesa code", "SYN0REFUND2");
    await press("It was sent");
    expect(await screen.findByText(/Not on the statement yet/)).toBeVisible();
    expect(screen.getByText("SYN0REFUND2")).toBeVisible();
    await press("The money came back");
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText("Reason"), "Number was closed");
    await userEvent.click(within(dialog).getByRole("button", { name: "Record that it came back" }));
    expect(await screen.findByText("The money is on the customer's account again.")).toBeVisible();
  });

  it("tells whoever is both preparer and approver that someone else approves", async () => {
    const view = await open("superadmin", "RFD-2026-00001");
    await press("Send to the director");
    expect(await screen.findByText(/someone else has to approve it/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
    view.unmount();
  });

  it("confirms the statement line of a sent refund and undoes a wrong one", async () => {
    await open("finance", "RFD-2026-00003");
    await press("Confirm SYNOUT001");
    expect(await screen.findByTestId("refund-line")).toHaveTextContent("SYNOUT001");
    expect(screen.queryByRole("button", { name: "The money came back" })).toBeNull();
    await press("Wrong line");
    await type("Reason", "Another customer's");
    await press("Undo the match");
    expect(await screen.findByRole("button", { name: "Confirm SYNOUT001" })).toBeVisible();
  });
});

describe("where refunds go", () => {
  it("a number saved by the seller is checked by finance, not by them", async () => {
    const page = `/customers/${refundCustomers().clear.id}?tab=credit`;
    const view = await signInSeller(page);
    await userEvent.click(await screen.findByText("Add a number or account"));
    await type("M-Pesa number", "0700 000 999");
    await type("Name it is registered in", "Synthetic Buyer");
    await press("Save for this customer");
    const saved = async () =>
      (await screen.findByText("M-Pesa +254700000999")).closest<HTMLElement>("li")!;
    expect(within(await saved()).queryByRole("button", { name: "Mark checked" })).toBeNull();
    view.unmount();

    signInAs("finance", page);
    await userEvent.click(within(await saved()).getByRole("button", { name: "Mark checked" }));
    await type("How did you check it?", "Called the owner");
    await press("It is the customer's");
    expect(await within(await saved()).findByText(/^Checked by Joyce Otieno/)).toBeVisible();
  });
});
