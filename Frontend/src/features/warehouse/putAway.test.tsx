import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

describe("put away", () => {
  it("suggests bins for part of a lot and puts it in the chosen one", async () => {
    signInAs("warehouse", "/warehouse/put-away");
    await userEvent.click(
      await screen.findByRole("button", { name: "Put away Paracetamol 500mg tablets lot PA-2405" }),
    );
    const panel = screen.getByRole("region", { name: "Put away" });
    const qty = within(panel).getByLabelText(/^How many/);
    expect(qty).toHaveValue("1200");
    await userEvent.clear(qty);
    await userEvent.type(qty, "100");
    await userEvent.click(within(panel).getByRole("button", { name: "Suggest bins" }));
    const picker = await within(panel).findByTestId("bin-picker");
    expect(picker).toHaveTextContent("Pick shelves");
    const best = within(picker).getByRole("button", { name: /H3-PICK-A01-1A/ });
    expect(best).toHaveTextContent("Holds this product already");
    await userEvent.click(best);
    await userEvent.click(within(panel).getByRole("button", { name: "Put in H3-PICK-A01-1A" }));
    expect(await screen.findByTestId("put-away-done")).toHaveTextContent(
      "H1-RECV-A01-1A → H3-PICK-A01-1A",
    );
    expect(
      within(screen.getByRole("region", { name: "Waiting stock" })).getByText("1100 tablet"),
    ).toBeVisible();
  });

  it("refuses a controlled product in a pick bin, in plain words", async () => {
    signInAs("warehouse", "/warehouse/put-away");
    await userEvent.click(
      await screen.findByRole("button", { name: "Put away Morphine 10mg/mL injection lot MO-77" }),
    );
    const panel = screen.getByRole("region", { name: "Put away" });
    await userEvent.click(within(panel).getByRole("button", { name: "Suggest bins" }));
    expect(await within(panel).findByTestId("bin-picker")).toHaveTextContent("Controlled drugs");
    await userEvent.type(within(panel).getByLabelText(/^Scan the bin/), "H3-PICK-A01-1B{Enter}");
    await within(panel).findByText("✓ Bin H3-PICK-A01-1B chosen");
    await userEvent.click(within(panel).getByRole("button", { name: "Put in H3-PICK-A01-1B" }));
    const alert = await within(screen.getByTestId("put-away-answer")).findByRole("alert");
    expect(alert).toHaveTextContent("This bin can't take these goods.");
    expect(alert).toHaveTextContent("a controlled product is stored only in the controlled zone");
  });

  it("sends a whole pallet straight to a dispatch lane", async () => {
    signInAs("warehouse", "/warehouse/put-away");
    await userEvent.click(await screen.findByRole("button", { name: /Pallet 395212340000000017/ }));
    const panel = screen.getByRole("region", { name: "Put away" });
    await userEvent.click(
      within(panel).getByRole("button", { name: "Straight to a dispatch lane" }),
    );
    const picker = await within(panel).findByTestId("bin-picker");
    expect(picker).toHaveTextContent("Dispatch lane");
    await userEvent.click(within(picker).getByRole("button", { name: /H1-DISP-A01-1A/ }));
    await userEvent.click(within(panel).getByRole("button", { name: "Put in H1-DISP-A01-1A" }));
    expect(await screen.findByTestId("put-away-done")).toHaveTextContent(
      "H1-RECV-A01-1A → H1-DISP-A01-1A",
    );
  });
});

describe("refill tasks", () => {
  it("asks why not the earliest lot, then takes it into the lift and to the bin", async () => {
    signInAs("warehouse", "/warehouse/tasks");
    const list = await screen.findByRole("list", { name: "Tasks" });
    expect(list).toHaveTextContent("raised by Medina");
    await userEvent.click(within(list).getByRole("link", { name: /Refill H3-PICK-A01-1A/ }));
    const sources = await screen.findByRole("list", { name: "Where to take it from" });
    const [earliest, later] = within(sources).getAllByRole("button");
    expect(earliest).toHaveTextContent("Earliest expiry");
    expect(earliest).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(later!);
    expect(screen.getByLabelText(/^How many/)).toHaveValue("280");
    await userEvent.click(screen.getByRole("button", { name: "Take" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "An earlier-expiring lot is waiting: take it first, or say why not.",
    );
    await userEvent.type(
      screen.getByLabelText("Why not the earliest lot?"),
      "earliest lot is behind a pallet",
    );
    await userEvent.click(screen.getByRole("button", { name: "Take" }));
    expect(await screen.findByTestId("task-status")).toHaveTextContent("In the lift");
    await userEvent.click(
      await screen.findByRole("button", { name: "Take from lift to H3-PICK-A01-1A" }),
    );
    await waitFor(() => expect(screen.getByTestId("task-status")).toHaveTextContent("Done"));
    expect(screen.getByRole("status")).toHaveTextContent("Refilled H3-PICK-A01-1A");
  });

  it("shows done tasks only when asked", async () => {
    signInAs("warehouse", "/warehouse/tasks");
    const list = await screen.findByRole("list", { name: "Tasks" });
    expect(within(list).queryByText(/H3-PICK-A02-1A/)).toBeNull();
    await userEvent.click(screen.getByLabelText("Show done and cancelled tasks too"));
    await waitFor(() =>
      expect(screen.getByRole("list", { name: "Tasks" })).toHaveTextContent(
        "Refill H3-PICK-A02-1A",
      ),
    );
  });
});

describe("pick bin minimum and maximum", () => {
  it("lets the head of the warehouse set a pick bin, which raises a refill", async () => {
    signInAs("headmain", "/warehouse/pick-bins");
    await screen.findByRole("table", { name: "Pick bin settings" });
    await userEvent.click(screen.getByRole("button", { name: "Set a pick bin" }));
    const form = screen.getByRole("region", { name: "Set a pick bin" });
    await userEvent.type(within(form).getByLabelText("Pick bin"), "H3-PICK-A01-1B{Enter}");
    await userEvent.type(within(form).getByLabelText("Find a stock item"), "amox");
    await userEvent.click(await within(form).findByRole("button", { name: /Amoxicillin/ }));
    await userEvent.type(within(form).getByLabelText("Minimum"), "10");
    await userEvent.type(within(form).getByLabelText("Maximum"), "50");
    await userEvent.click(within(form).getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Set a pick bin" })).toBeNull(),
    );
    const row = (await screen.findAllByTestId("pick-bin-row")).find((r) =>
      r.textContent?.includes("H3-PICK-A01-1B"),
    )!;
    expect(row).toHaveTextContent("Amoxicillin");
    expect(within(row).getByRole("link", { name: "Low · refill" })).toBeVisible();
  });

  it("is not offered to a warehouse operator", async () => {
    signInAs("warehouse", "/warehouse/put-away");
    await screen.findByRole("region", { name: "Waiting stock" });
    expect(screen.getByRole("link", { name: "Put away" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "Pick bins" })).toBeNull();
  });
});
