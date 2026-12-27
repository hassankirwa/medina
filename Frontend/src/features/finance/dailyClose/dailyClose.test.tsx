import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import { mockDay } from "../../../mocks/dailyClose";
import { createMockSession } from "../../../mocks/mockSession";
import { branches } from "../../../mocks/personas";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

const day = (back: number) => `/finance/close-day?branch=${branches.main.id}&day=${mockDay(back)}`;

describe("close the day", () => {
  it("hides what is expected until the cash is counted, then shows the shortage", async () => {
    signInAs("headmain", day(0));
    const cash = await screen.findByLabelText("Cash in the till, KES");
    expect(screen.queryByText("Expected")).toBeNull();
    expect(screen.queryByText("13,000.00")).toBeNull();
    await userEvent.type(cash, "12,500");
    await userEvent.click(screen.getByRole("button", { name: "Save the count" }));
    expect(await screen.findByTestId("cash-difference")).toHaveTextContent("KES 500.00 short");

    // Whoever counted can explain it but not approve it.
    await userEvent.type(screen.getByLabelText("Why is the cash different?"), "Wrong change");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Reason: Wrong change")).toBeVisible();
    expect(screen.getByText(/someone else has to approve the difference/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Approve the difference and close" })).toBeDisabled();
  });

  it("lets the head of branch approve a clerk's explained shortage, and reopen the day", async () => {
    signInAs("headmain", day(1));
    expect(await screen.findByTestId("cash-difference")).toHaveTextContent("KES 500.00 short");
    await userEvent.click(screen.getByRole("button", { name: "Approve the difference and close" }));
    expect(await screen.findByText(/^Closed by/)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Reopen the day" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText("Reason"), "The note was found");
    await userEvent.click(within(dialog).getByRole("button", { name: "Reopen" }));
    expect(await screen.findByLabelText("Cash in the till, KES")).toBeVisible();
  });

  it("records cash taken to the bank once per slip", async () => {
    signInAs("headmain", day(0));
    const bank = await screen.findByRole("region", { name: "Cash taken to the bank" });
    const send = async () => {
      await userEvent.type(within(bank).getByLabelText("Amount banked, KES"), "8000");
      await userEvent.type(within(bank).getByLabelText("Deposit slip number"), "4471");
      await userEvent.click(within(bank).getByRole("button", { name: "Record it" }));
    };
    await send();
    const way = screen.getByRole("region", { name: "Money on its way" });
    expect(await within(way).findByText(/slip 4471/)).toBeVisible();
    await send();
    expect(await within(bank).findByText("This deposit slip is already recorded.")).toBeVisible();
  });
});

describe("daily reconciliation", () => {
  it("shows every branch and lets finance explain an item once", async () => {
    signInAs("finance", "/finance/reconciliation");
    const table = await screen.findByRole("table");
    for (const b of [branches.main, branches.mombasa, branches.kisumu])
      expect(within(table).getByRole("link", { name: b.name })).toBeVisible();
    expect(within(table).getByText("500.00 short")).toBeVisible();
    expect(screen.getByRole("heading", { name: "Needs a person (2)" })).toBeVisible();
    // Money with no customer is matched, never explained away.
    expect(screen.getAllByRole("button", { name: "Explain" })).toHaveLength(1);
    expect(screen.getByRole("link", { name: "Match it" })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Explain" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText("What happened?"), "Paid to the old till");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("heading", { name: "Needs a person (1)" })).toBeVisible();
    expect(screen.getByText(/Paid to the old till/)).toBeVisible();
  });

  it("confirms the statement line of till money moved to Gulf", async () => {
    signInAs("finance", "/finance/reconciliation");
    await userEvent.click(
      await screen.findByRole("button", { name: "Confirm SYNFT001 for TRF-2026-00001" }),
    );
    await waitFor(() =>
      expect(screen.getByText("Everything moved is on both statements.")).toBeVisible(),
    );
  });

  it("is not for a branch", async () => {
    signInAs("headmain", "/finance/reconciliation");
    expect(await screen.findByText(/don't have access|no access/i)).toBeVisible();
  });
});

describe("statement closing balances at month end", () => {
  it("asks why when the statement and the ledger differ", async () => {
    signInAs("finance", `/finance/close?month=${mockDay(0).slice(0, 7)}`);
    await userEvent.click(
      await screen.findByRole("button", { name: /^Enter the closing balance of/ }),
    );
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/^Closing balance/), "3150");
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();
    await userEvent.type(within(dialog).getByLabelText("Why is it different?"), "A KES 50 tip");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Explained")).toBeVisible();
  });
});
