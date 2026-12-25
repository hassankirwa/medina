import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import { mockCustomers } from "../../../mocks/customers";
import { createMockSession } from "../../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

const CUSTOMER_MESSAGE =
  "QA00TEST01 Confirmed. Ksh2,040.00 sent to Gulf African Bank-Paybill for account 0900364801 on 6/10/26 at 10:29 AM";

describe("payment checker status page", () => {
  it("warns about a silent phone and lets the director approve one, showing the code once", async () => {
    signInAs("director", "/settings/payment-checker");
    const phones = await screen.findByTestId("checker-phones");
    expect(await screen.findByRole("alert")).toHaveTextContent(/silent for over 10 minutes/);
    await userEvent.click(
      within(phones).getByRole("button", { name: "Approve Gulf alerts phone, Mombasa" }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByTestId("pairing-code")).toHaveTextContent("40715283");
    await userEvent.click(within(dialog).getByRole("button", { name: "Done" }));
    await waitFor(() => expect(screen.queryByTestId("pairing-code")).toBeNull());
    expect(
      within(phones).queryByRole("button", { name: "Approve Gulf alerts phone, Mombasa" }),
    ).toBeNull();
    // The director does not keep the patterns.
    expect(screen.queryByTestId("checker-patterns")).toBeNull();
  });

  it("refuses a pattern without a real message it reads", async () => {
    signInAs("finance", "/settings/payment-checker");
    expect(await screen.findByTestId("no-patterns")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Add a pattern" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/^Name/), "Till receipt");
    await userEvent.type(within(dialog).getByLabelText(/^Pattern/), "(?<amount>\\d+) received");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save pattern" }));
    expect(await within(dialog).findByText(/never written from guesses/)).toBeVisible();
    // Finance also sees what no pattern read, balance removed.
    expect(within(screen.getByTestId("checker-unread")).getByText(/balance removed/)).toBeVisible();
  });

  it("is closed to a warehouse operator", async () => {
    signInAs("warehouse", "/settings/payment-checker");
    await waitFor(() =>
      expect(screen.getByText("No access to the payment checker")).toBeInTheDocument(),
    );
  });
});

describe("customer money and the seller's code check", () => {
  it("confirms a code once, refuses it again, and never confirms a pasted message", async () => {
    const customer = mockCustomers()[0];
    if (!customer) throw new Error("no mock customer");
    signInAs("head", `/customers/${customer.id}?tab=credit`);
    const figures = await screen.findByTestId("customer-money");
    expect(within(figures).getByText("KES 500.00")).toBeVisible();
    const waiting = await screen.findByTestId("waiting-receipts");
    expect(await within(waiting).findByText(/1,500\.00/)).toBeVisible();
    expect(waiting).not.toHaveTextContent("QA00TEST02");

    const code = screen.getByLabelText(/^Code or message/);
    await userEvent.type(code, "QA00TEST02");
    await userEvent.click(screen.getByRole("button", { name: "Check the code" }));
    const result = await screen.findByTestId("code-result");
    expect(await within(result).findByText("Confirmed")).toBeVisible();
    await waitFor(() =>
      expect(within(screen.getByTestId("customer-money")).getByText("KES 1,500.00")).toBeVisible(),
    );

    await userEvent.type(code, "QA00TEST02");
    await userEvent.click(screen.getByRole("button", { name: "Check the code" }));
    expect(
      await within(screen.getByTestId("code-result")).findByText("Code already used"),
    ).toBeVisible();

    await userEvent.clear(code);
    await userEvent.type(code, CUSTOMER_MESSAGE);
    await userEvent.click(screen.getByRole("button", { name: "Check the code" }));
    const notSeen = screen.getByTestId("code-result");
    expect(await within(notSeen).findByText("Not seen yet")).toBeVisible();
    expect(notSeen).toHaveTextContent(/not proof/);
  });

  it("lets someone other than the recorder mark a waiting payment checked", async () => {
    const customer = mockCustomers()[0];
    if (!customer) throw new Error("no mock customer");
    signInAs("head", `/customers/${customer.id}?tab=credit`);
    const credits = await screen.findByTestId("customer-credits");
    expect(within(credits).getByText("Waiting for confirmation")).toBeVisible();
    await userEvent.click(within(credits).getByRole("button", { name: "Mark checked" }));
    await userEvent.type(
      within(credits).getByLabelText(/^Where you saw it/),
      "Seen in the Mombasa till messages",
    );
    await userEvent.click(within(credits).getByRole("button", { name: "Checked" }));
    expect(await within(credits).findByText(/Checked by hand by Mary Achieng/)).toBeVisible();
    expect(within(screen.getByTestId("customer-money")).getByText("KES 500.00")).toBeVisible();
  });
});
