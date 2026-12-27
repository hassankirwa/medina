import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import type { Me } from "../../../api/client";
import { createMockSession } from "../../../mocks/mockSession";
import { personas as personas, branches } from "../../../mocks/personas";
import { addDriverLink, addWaitingPayment, noteCollected } from "../../../mocks/takePayment";
import { paySums } from "./api";

function signInAs(persona: string | null, path: string) {
  if (persona) window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

function meOf(id: string): Me {
  const p = personas.find((x) => x.id === id);
  if (!p || "error" in p.me) throw new Error(`no persona ${id}`);
  return p.me;
}

// Mock order 37: confirmed at the main branch, KES 440.80 with VAT.
const ORDER = "51000000-0000-4000-8000-000000000037";
// Mock run 2: on the road with order 33.
const RUN = "54000000-0000-4000-8000-000000000002";
const ORDER_33 = "51000000-0000-4000-8000-000000000033";

describe("what the counter form adds up to", () => {
  it("gives change only from cash and says what is left", () => {
    expect(paySums("440.80", { balance: "", mpesa: [], cash: "500" })).toEqual({
      paid: 500,
      change: 59.2,
      left: 0,
    });
    expect(paySums("440.80", { balance: "100", mpesa: ["200"], cash: "" })).toEqual({
      paid: 300,
      change: 0,
      left: 140.8,
    });
  });
});

describe("take payment on an order", () => {
  it("takes cash, shows the receipt and the change, and the order is paid", async () => {
    signInAs("headmain", `/sales/orders/${ORDER}`);
    const card = await screen.findByTestId("order-payment");
    expect(within(card).getByTestId("payment-status")).toHaveTextContent("KES 440.80 still to pay");
    await userEvent.type(within(card).getByLabelText(/^Cash handed over/), "500");
    expect(within(card).getByTestId("pay-change")).toHaveTextContent("KES 59.20");
    await userEvent.click(within(card).getByRole("button", { name: "Take payment" }));

    const receipt = await within(card).findByRole("status");
    expect(receipt).toHaveTextContent(/Receipt PT-MAIN-000001/);
    expect(receipt).toHaveTextContent("Give back KES 59.20 change");
    await waitFor(() =>
      expect(within(card).getByTestId("payment-status")).toHaveTextContent("Paid"),
    );
    expect(await within(card).findByTestId("payment-taking")).toHaveTextContent("Cash");
  });

  it("refuses too little and says how much is still to pay", async () => {
    signInAs("headmain", `/sales/orders/${ORDER}`);
    const card = await screen.findByTestId("order-payment");
    await userEvent.type(within(card).getByLabelText(/^Cash handed over/), "100");
    expect(within(card).getByTestId("pay-left")).toHaveTextContent("KES 340.80");
    await userEvent.click(within(card).getByRole("button", { name: "Take payment" }));
    const alert = await within(card).findByRole("alert");
    expect(alert).toHaveTextContent("That isn't enough to pay the order.");
    expect(alert).toHaveTextContent("KES 340.80 still to pay");
  });
});

describe("payments waiting", () => {
  it("confirms an exact match with one click", async () => {
    // Part paid on the road: KES 400.00 left, which no other order owes.
    noteCollected(RUN, 9, ORDER, { method: "cash", amount: "40.80" }, meOf("headmain"));
    addWaitingPayment({
      code: "TLK4TEST01",
      amount: "400.00",
      branch_id: branches.main.id,
      payer_name: "NEEMA MINI MART",
    });
    signInAs("headmain", "/finance/payments/waiting");
    const rows = await screen.findAllByTestId("waiting-payment");
    const row = rows.find((r) => r.textContent?.includes("NEEMA MINI MART"));
    if (!row) throw new Error("no waiting payment from Neema");
    expect(within(row).getByText("New")).toBeVisible();
    await userEvent.click(within(row).getByRole("button", { name: "Confirm for SO-00037" }));
    expect(await screen.findByText(/SO-00037: Paid/)).toBeVisible();
  });

  it("asks for the customer's code when several orders are for the amount", async () => {
    signInAs("headmain", "/finance/payments/waiting");
    const rows = await screen.findAllByTestId("waiting-payment");
    const row = rows.find((r) => r.textContent?.includes("JANE WANJIKU"));
    if (!row) throw new Error("no waiting payment from Jane");
    expect(within(row).getByLabelText(/Last 4 characters of the customer/)).toBeVisible();
  });
});

describe("the driver's page", () => {
  it("shows each stop with PAID once the order is paid, with no sign-in", async () => {
    addDriverLink(RUN, "driver-token-1");
    noteCollected(RUN, 1, ORDER_33, { method: "cash", amount: "99999.00" }, meOf("headmain"));
    signInAs(null, "/driver/driver-token-1");
    const stop = await screen.findByTestId("driver-stop");
    expect(within(stop).getByText("PAID")).toBeVisible();
    expect(screen.getByRole("heading", { name: /DR-00002/ })).toBeVisible();
  });

  it("says the link no longer works when it is stopped", async () => {
    signInAs(null, "/driver/not-a-real-token");
    expect(await screen.findByText("This link no longer works")).toBeVisible();
  });
});
