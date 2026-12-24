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

describe("sites and locations", () => {
  it("shows the main warehouse's zones and lets its head retire a bin", async () => {
    signInAs("headmain", "/settings/locations");
    const zones = await screen.findByTestId("zones");
    const quar = within(zones).getByRole("button", { name: "H1-QUAR" }).closest("tr")!;
    expect(quar).toHaveTextContent("Quarantine");
    expect(quar).toHaveTextContent("1110");
    await userEvent.click(within(quar).getByRole("button", { name: "H1-QUAR" }));
    const bins = await screen.findByTestId("zone-bins");
    await userEvent.click(within(bins).getByRole("button", { name: "Retire H1-QUAR-A01-1A" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/^Why/), "rack moved");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(
        within(screen.getByTestId("zone-bins")).getByRole("button", {
          name: "Reopen H1-QUAR-A01-1A",
        }),
      ).toBeInTheDocument(),
    );
  });

  it("refuses to retire a location that holds stock", async () => {
    signInAs("headmain", "/settings/locations");
    const zones = await screen.findByTestId("zones");
    await userEvent.click(within(zones).getByRole("button", { name: "MAIN.WH" }));
    const bins = await screen.findByTestId("zone-bins");
    await userEvent.click(within(bins).getByRole("button", { name: "Retire MAIN.WH" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/^Why/), "replaced by bins");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/still holds stock/)).toBeVisible();
  });

  it("checks and makes bins from a range", async () => {
    signInAs("headmain", "/settings/locations");
    await screen.findByTestId("zones");
    await userEvent.click(screen.getByRole("button", { name: "Add range" }));
    await userEvent.clear(screen.getByLabelText("Range 1 hall"));
    await userEvent.type(screen.getByLabelText("Range 1 hall"), "3");
    await userEvent.type(screen.getByLabelText("Range 1 zone"), "pack");
    await userEvent.clear(screen.getByLabelText("Range 1 last bay"));
    await userEvent.type(screen.getByLabelText("Range 1 last bay"), "3");
    await userEvent.click(screen.getByRole("button", { name: "Check" }));
    expect(await screen.findByTestId("generate-result")).toHaveTextContent(
      "These ranges make 3 bins.",
    );
    await userEvent.click(screen.getByRole("button", { name: "Make bins" }));
    await waitFor(() =>
      expect(screen.getByTestId("generate-result")).toHaveTextContent(
        "Made 3 bins; 0 were already there.",
      ),
    );
    expect(
      await within(screen.getByTestId("zones")).findByRole("button", { name: "H3-PACK" }),
    ).toBeVisible();
  });

  it("finds a location by an old code", async () => {
    signInAs("headmain", "/settings/locations");
    const zones = await screen.findByTestId("zones");
    await userEvent.click(within(zones).getByRole("button", { name: "H1-QUAR" }));
    const bins = await screen.findByTestId("zone-bins");
    await userEvent.click(
      within(bins).getByRole("button", { name: "Old code for H1-QUAR-B01-1A" }),
    );
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByLabelText(/^Old code/), "main-q-1");
    await userEvent.type(within(dialog).getByLabelText(/^Why/), "old label");
    await userEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await userEvent.type(screen.getByLabelText(/^Scan or type a code/), "MAIN-Q-1");
    await userEvent.click(screen.getByRole("button", { name: "Find" }));
    expect(await screen.findByTestId("lookup-result")).toHaveTextContent("H1-QUAR-B01-1A");
    expect(screen.getByTestId("lookup-result")).toHaveTextContent("old code MAIN-Q-1");
  });

  it("lets a warehouse operator print but not make or retire bins", async () => {
    signInAs("warehouse", "/settings/locations");
    const zones = await screen.findByTestId("zones");
    expect(within(zones).getByRole("button", { name: "Bin labels for H1-QUAR" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Add range" })).toBeNull();
    await userEvent.click(within(zones).getByRole("button", { name: "H1-QUAR" }));
    const bins = await screen.findByTestId("zone-bins");
    expect(within(bins).queryByRole("button", { name: /^Retire/ })).toBeNull();
  });
});
