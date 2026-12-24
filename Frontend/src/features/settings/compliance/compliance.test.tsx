import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import { checkDigitOk } from "../../../mocks/compliance";
import { createMockSession } from "../../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("compliance and codes", () => {
  it("shows the demo banner on every screen while codes are demo values", async () => {
    signInAs("director", "/workspace");
    expect(await screen.findByTestId("demo-banner")).toHaveTextContent("DEMO – NOT FOR REAL STOCK");
  });

  it("lets an admin change a GLN and see it in the history", async () => {
    signInAs("admin", "/settings/compliance");
    const sites = await screen.findByTestId("sites");
    const row = within(sites).getByText("Mombasa branch").closest("tr")!;
    await userEvent.click(within(row).getByRole("button", { name: "Edit" }));
    const gln = await screen.findByLabelText("GLN");
    await userEvent.clear(gln);
    await userEvent.type(gln, "9521234000143");
    await userEvent.type(
      within(screen.getByRole("dialog")).getByLabelText(/^Why/),
      "moved to Kakamega's number",
    );
    await userEvent.click(screen.getByRole("button", { name: "Save site" }));
    const history = await screen.findByTestId("history");
    expect(await within(history).findByText(/site\.gln/)).toBeVisible();
    expect(history).toHaveTextContent("9521234000181 → 9521234000143");
  });

  it("refuses a wrong check digit with the field's message", async () => {
    signInAs("admin", "/settings/compliance");
    const sites = await screen.findByTestId("sites");
    const row = within(sites).getByText("Mombasa branch").closest("tr")!;
    await userEvent.click(within(row).getByRole("button", { name: "Edit" }));
    const gln = await screen.findByLabelText("GLN");
    await userEvent.clear(gln);
    await userEvent.type(gln, "9521234000182");
    await userEvent.type(within(screen.getByRole("dialog")).getByLabelText(/^Why/), "typo");
    await userEvent.click(screen.getByRole("button", { name: "Save site" }));
    expect(await screen.findByText("GLN check digit is wrong")).toBeVisible();
  });

  it("shows why going live is refused, and a director only views", async () => {
    signInAs("director", "/settings/compliance");
    const blockers = await screen.findByTestId("go-live-blockers");
    expect(blockers).toHaveTextContent("GS1's example (952)");
    expect(screen.queryByRole("button", { name: "Change settings" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Ask to go live" })).toBeNull();
  });

  it("refuses the screen to a head of branch, who has no compliance access", async () => {
    signInAs("head", "/settings/compliance");
    expect(await screen.findByRole("heading", { name: /No access/ })).toBeVisible();
  });

  it("checks digits the way the GS1 module does", () => {
    expect(checkDigitOk("9521234000013")).toBe(true);
    expect(checkDigitOk("395212340000010013")).toBe(true);
    expect(checkDigitOk("9521234000014")).toBe(false);
  });
});
