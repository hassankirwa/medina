import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import type { Me } from "../../../api/client";
import { createMockSession } from "../../../mocks/mockSession";
import { moneyOf } from "../../../mocks/paymentChecker";
import { branches, personas } from "../../../mocks/personas";
import { holdAccess, mayConfirm, type BalanceHold } from "./api";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

function meOf(id: string): Me {
  const p = personas.find((x) => x.id === id);
  if (!p || "error" in p.me) throw new Error(`no persona ${id}`);
  return p.me;
}

// Mock order 37: confirmed at the main branch, one box at KES 380.00 (440.80 with VAT).
const ORDER = "51000000-0000-4000-8000-000000000037";
const UHURU = "c2000000-0000-4000-8000-000000000087";

function credit(open: string, branch: (typeof branches)[keyof typeof branches], doc: string) {
  moneyOf(UHURU).credits.push({
    line_id: crypto.randomUUID(),
    held: "0.00",
    refunding: "0.00",
    payment_id: crypto.randomUUID(),
    document: doc,
    date: "2026-12-20",
    method: "mpesa",
    branch_id: branch.id,
    branch_name: branch.name,
    recorded_by_id: "00000000-0000-4000-8000-0000000000ab",
    open,
    confirmation: "receipt",
    checked_by_name: "Checker",
  });
}

function hold(over: Partial<BalanceHold>): BalanceHold {
  return {
    id: "h1",
    customer_id: UHURU,
    customer_name: "Uhuru",
    order_id: ORDER,
    order_code: "SO-37",
    source_line_id: "l1",
    source_document: "RCP-1",
    source_date: "2026-12-20",
    amount: "100.00",
    applied: "0.00",
    released: "0.00",
    remaining: "100.00",
    status: "awaiting_approval",
    receiving_branch_id: branches.mombasa.id,
    receiving_branch_name: branches.mombasa.name,
    selling_branch_id: branches.main.id,
    selling_branch_name: branches.main.name,
    cross_branch: true,
    overdue: false,
    request_reason: null,
    agreed_by: "Jane",
    requested_by_id: "someone-else",
    requested_by_name: "Someone",
    requested_at: "2026-12-24T10:00:00Z",
    approved_by_id: null,
    approved_by_name: null,
    approved_at: null,
    self_approved: null,
    released_by_name: null,
    released_at: null,
    release_reason: null,
    uses: [],
    version: 1,
    ...over,
  };
}

describe("balance hold access", () => {
  it("lets a head of branch use, confirm and release only at their branch", () => {
    const head = meOf("headmain");
    expect(holdAccess(head, branches.main.id)).toEqual({
      use: true,
      approve: true,
      override: true,
      release: true,
    });
    expect(holdAccess(head, branches.kisumu.id).use).toBe(false);
    expect(mayConfirm(head, hold({}))).toBe(true);
    expect(mayConfirm(head, hold({ status: "held" }))).toBe(false);
    expect(mayConfirm(head, hold({ selling_branch_id: branches.kisumu.id }))).toBe(false);
  });

  it("never lets someone allow their own request against overdue invoices", () => {
    const head = meOf("headmain");
    expect(mayConfirm(head, hold({ overdue: true, cross_branch: false }))).toBe(true);
    expect(
      mayConfirm(head, hold({ overdue: true, cross_branch: false, requested_by_id: head.user_id })),
    ).toBe(false);
  });

  it("keeps money from another branch from a seller without the Balance approver role", () => {
    const agent = meOf("agent");
    const at = agent.branches[0]?.branch.id ?? branches.main.id;
    expect(holdAccess(agent, at).approve).toBe(false);
    expect(mayConfirm(agent, hold({ selling_branch_id: at }))).toBe(false);
  });
});

describe("customer balance on an order", () => {
  it("holds the branch's own money at once and gives it back with a reason", async () => {
    credit("200.00", branches.main, "RCP-2026-00901");
    signInAs("headmain", `/sales/orders/${ORDER}`);
    const card = await screen.findByTestId("order-balance");
    expect(within(card).getByTestId("balance-available")).toHaveTextContent("KES 200.00");
    expect(within(card).getByTestId("still-to-pay")).toHaveTextContent("KES 440.80");

    await userEvent.type(within(card).getByLabelText(/^Amount to use/), "150");
    await userEvent.type(within(card).getByLabelText(/^Who at the customer agreed/), "Jane");
    await userEvent.click(within(card).getByRole("button", { name: "Use balance" }));

    const row = await within(card).findByTestId("balance-hold");
    expect(within(row).getByText("Held for the order")).toBeVisible();
    await waitFor(() =>
      expect(within(card).getByTestId("still-to-pay")).toHaveTextContent("KES 290.80"),
    );
    expect(within(card).getByTestId("balance-available")).toHaveTextContent("KES 50.00");

    await userEvent.click(within(row).getByRole("button", { name: "Give back" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText("Reason"), "Customer will pay cash");
    await userEvent.click(within(dialog).getByRole("button", { name: "Give back" }));
    await waitFor(() =>
      expect(within(card).getByTestId("balance-available")).toHaveTextContent("KES 200.00"),
    );
    expect(within(card).getByText("Given back")).toBeVisible();
  });

  it("makes money received at another branch wait for a Balance approver", async () => {
    credit("100.00", branches.mombasa, "RCP-2026-00902");
    signInAs("headmain", `/sales/orders/${ORDER}`);
    const card = await screen.findByTestId("order-balance");
    expect(within(card).getByText(/received at Mombasa/)).toBeVisible();

    await userEvent.type(within(card).getByLabelText(/^Amount to use/), "100");
    await userEvent.type(within(card).getByLabelText(/^Who at the customer agreed/), "Jane");
    await userEvent.click(within(card).getByRole("button", { name: "Use balance" }));

    const row = await within(card).findByTestId("balance-hold");
    expect(within(row).getByText("Waiting for confirmation")).toBeVisible();
    await userEvent.click(within(row).getByRole("button", { name: "Confirm my request" }));
    expect(await within(row).findByText("Held for the order")).toBeVisible();
    expect(within(row).getByText(/their own request/)).toBeVisible();
  });
});
