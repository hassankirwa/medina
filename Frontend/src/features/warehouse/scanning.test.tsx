import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";
import { celsius, tenthsOf } from "./scanApi";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

async function scanCode(code: string) {
  await screen.findByText("No scans here yet.");
  await userEvent.type(screen.getByLabelText("Scan a code"), `${code}{Enter}`);
  return within(await screen.findByTestId("scan-answer")).findByRole("status");
}

describe("scan and do", () => {
  it("fills product, lot, expiry and serial from a pack's code", async () => {
    signInAs("warehouse", "/warehouse/scan");
    const answer = await scanCode("(01)09521234001010(17)300600(10)LOT-A1(21)SN0001");
    expect(answer).toHaveTextContent("Accepted");
    expect(answer).toHaveTextContent("Paracetamol 500mg tablets");
    expect(answer).toHaveTextContent("LOT-A1");
    expect(answer).toHaveTextContent("2030-06-30");
    expect(answer).toHaveTextContent("SN0001");
    const recent = screen.getByRole("region", { name: "Recent scans" });
    await waitFor(() => expect(within(recent).getByText(/lot LOT-A1/)).toBeVisible());
  });

  it("refuses an expired pack in red, with the reason", async () => {
    signInAs("warehouse", "/warehouse/scan");
    const answer = await scanCode("(01)09521234001010(17)200100(10)OLD-1(21)SN9");
    expect(answer).toHaveTextContent("Refused");
    expect(answer).toHaveTextContent("this pack has expired");
  });

  it("moves a scanned pack between two locations", async () => {
    signInAs("warehouse", "/warehouse/scan");
    await screen.findByText("No scans here yet.");
    await userEvent.click(screen.getByRole("radio", { name: "Move stock" }));
    await userEvent.type(screen.getByLabelText("From location"), "MAIN.WH{Enter}");
    await userEvent.type(screen.getByLabelText("To location"), "MAIN.WH{Enter}");
    await userEvent.type(
      screen.getByLabelText("Scan the pack to move"),
      "(01)09521234001010(17)300600(10)LOT-A1(21)SN0001{Enter}",
    );
    expect(await within(screen.getByTestId("scan-answer")).findByRole("status")).toHaveTextContent(
      "Moved",
    );
  });

  it("lets someone without the move permission only identify", async () => {
    signInAs("buyer", "/warehouse/scan");
    expect(await screen.findByRole("radio", { name: "Move stock" })).toBeDisabled();
    expect(screen.getByRole("radio", { name: "What is this?" })).toBeEnabled();
  });
});

describe("product gaps", () => {
  it("lists what each product still needs, filtered by gap", async () => {
    signInAs("warehouse", "/warehouse/product-gaps");
    expect(await screen.findByTestId("gap-summary")).toHaveTextContent(
      "10 of 12 approved SKUs have everything.",
    );
    expect(screen.getByText("Amoxicillin 500mg capsules")).toBeVisible();
    await userEvent.selectOptions(screen.getByLabelText("Missing"), "temperature_limits");
    await waitFor(() => expect(screen.queryByText("Amoxicillin 500mg capsules")).toBeNull());
    expect(screen.getByText("Insulin glargine 100 IU/mL")).toBeVisible();
  });
});

describe("warehouse handling on the product", () => {
  async function openParacetamol(persona: string) {
    signInAs(persona, "/products");
    const table = await screen.findByRole("table", { name: "Products" });
    await userEvent.click(within(table).getByRole("link", { name: /Paracetamol/ }));
    return screen.findByRole("region", { name: "Warehouse handling" });
  }

  it("lets the head of the main warehouse mark the product and set its limits", async () => {
    const panel = await openParacetamol("headmain");
    expect(await within(panel).findByTestId("controlled")).toHaveTextContent("Not decided yet");
    await userEvent.click(within(panel).getByRole("button", { name: "Edit flags" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.selectOptions(within(dialog).getByLabelText("Controlled"), "no");
    await userEvent.type(within(dialog).getByLabelText("Lowest °C"), "2");
    await userEvent.type(within(dialog).getByLabelText("Highest °C"), "8");
    await userEvent.type(within(dialog).getByLabelText("Look-alike group"), "Para 500");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(within(panel).getByTestId("controlled")).toHaveTextContent("No");
    expect(panel).toHaveTextContent("2.0 °C to 8.0 °C");
    expect(panel).toHaveTextContent("Para 500");
  });

  it("shows the flags but no edit button to the warehouse", async () => {
    const panel = await openParacetamol("warehouse");
    await within(panel).findByTestId("controlled");
    expect(within(panel).queryByRole("button", { name: "Edit flags" })).toBeNull();
  });
});

describe("temperatures", () => {
  it("reads and writes tenths of a degree", () => {
    expect(tenthsOf("2.5")).toBe(25);
    expect(tenthsOf("-18")).toBe(-180);
    expect(tenthsOf("")).toBeNull();
    expect(tenthsOf("2.55")).toBeNaN();
    expect(celsius(80)).toBe("8.0 °C");
    expect(celsius(null)).toBe("–");
  });
});
