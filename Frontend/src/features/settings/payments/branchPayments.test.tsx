import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import { createMockSession } from "../../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("branch payments", () => {
  it("starts every branch on DEMO numbers and lets its head put in the real till", async () => {
    signInAs("head", "/settings/branch-payments");
    const table = await screen.findByTestId("branch-accounts");
    expect(within(table).getAllByText("DEMO – cannot receive money").length).toBeGreaterThan(0);
    expect(within(table).queryByRole("button", { name: /Edit Kisumu/ })).toBeNull();

    await userEvent.click(
      within(table).getByRole("button", { name: "Edit Mombasa branch M-Pesa till" }),
    );
    const dialog = await screen.findByRole("dialog");
    const till = within(dialog).getByLabelText(/^Till number/);
    await userEvent.clear(till);
    await userEvent.type(till, "5123456");
    await userEvent.type(within(dialog).getByLabelText(/^Why/), "Number from Safaricom");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));

    const history = await screen.findByTestId("branch-accounts-history");
    expect(await within(history).findByText(/5123456/)).toBeVisible();
    expect(await within(table).findByText("Till 5123456")).toBeVisible();
  });

  it("refuses a till that is not 5 to 7 digits, on the field", async () => {
    signInAs("head", "/settings/branch-payments");
    const table = await screen.findByTestId("branch-accounts");
    await userEvent.click(
      within(table).getByRole("button", { name: "Edit Mombasa branch M-Pesa till" }),
    );
    const dialog = await screen.findByRole("dialog");
    const till = within(dialog).getByLabelText(/^Till number/);
    await userEvent.clear(till);
    await userEvent.type(till, "12a4");
    await userEvent.type(within(dialog).getByLabelText(/^Why/), "typo");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/digits/)).toBeVisible();
  });

  it("refuses the screen to a warehouse operator", async () => {
    signInAs("warehouse", "/settings/branch-payments");
    await waitFor(() =>
      expect(screen.getByText("No access to branch payment accounts")).toBeInTheDocument(),
    );
    expect(screen.queryByTestId("branch-accounts")).toBeNull();
  });
});
