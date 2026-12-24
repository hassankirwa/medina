import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import { createMockSession } from "../../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("branch payment accounts", () => {
  it("shows each branch's till and Gulf account, with demo values marked", async () => {
    signInAs("finance", "/finance/settings/payment-accounts");
    expect(await screen.findByRole("heading", { name: "Branch payment accounts" })).toBeVisible();
    expect(await screen.findByText("Paybill 985050, account 0900364801")).toBeVisible();
    expect(screen.getByText("Till DEMO-TILL-MSA")).toBeVisible();
    expect(screen.getAllByText("DEMO – cannot receive money").length).toBeGreaterThan(0);
  });
});
