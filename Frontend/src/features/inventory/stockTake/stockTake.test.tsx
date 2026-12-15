import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../../App";
import { createMockSession } from "../../../mocks/mockSession";

// Seeded at Nairobi HQ (mocks/stockCounts.ts): 000001 posted, 000002 cancelled, 000003 waiting
// for review (counted and submitted by Peter), 000004 counting and frozen (cold room).

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

async function openCount(reference: RegExp) {
  const table = await screen.findByRole("table", { name: "Stock counts, newest first" });
  await userEvent.click(within(table).getByRole("link", { name: reference }));
  return screen.findByRole("heading", { level: 1, name: reference });
}

describe("stock take", () => {
  it("lists counts with progress and filters them by status in the URL", async () => {
    signInAs("headmain", "/inventory/stock-take");
    const table = await screen.findByRole("table", { name: "Stock counts, newest first" });
    expect(within(table).getAllByRole("row")).toHaveLength(5);
    expect(within(table).getByText("Frozen")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Waiting for review" }));
    expect(window.location.search).toContain("status=submitted");
    expect(await within(table).findByRole("link", { name: "SC-MAIN-000003" })).toBeVisible();
    expect(within(table).queryByRole("link", { name: "SC-MAIN-000004" })).toBeNull();
  });

  it("refuses someone who neither counts nor reviews", async () => {
    signInAs("finance", "/inventory/stock-take");
    expect(await screen.findByRole("heading", { name: /No access to stock counts/ })).toBeVisible();
    const nav = screen.getByRole("navigation", { name: "Inventory sections" });
    expect(within(nav).queryByRole("link", { name: "Stock take" })).toBeNull();
  });

  it("lets a counter count blind, jump to a scanned lot and see what is left", async () => {
    signInAs("warehouse", "/inventory/stock-take");
    await openCount(/SC-MAIN-000004/);
    expect(screen.getByRole("note")).toHaveTextContent("frozen while it is counted");
    await waitFor(() =>
      expect(screen.getByRole("region", { name: "Progress" })).toHaveTextContent(
        "1 of 3 lines counted",
      ),
    );
    // Blind: the counted line shows no expected quantity.
    expect(screen.queryByText(/Expected/)).toBeNull();
    const submit = screen.getByRole("button", { name: "Submit for review" });
    expect(submit).toBeDisabled();
    expect(screen.getByText(/2 lines still need a count/)).toBeVisible();

    await userEvent.type(screen.getByLabelText(/Scan or type a lot/), "syn-sb-2601{Enter}");
    expect(await screen.findByRole("status")).toHaveTextContent("Lot SYN-SB-2601: line 1");
    const entry = await screen.findByRole("form", { name: "Count line 1" });
    await userEvent.type(within(entry).getByLabelText("Quantity counted"), "58");
    await userEvent.click(within(entry).getByRole("button", { name: "Save count" }));
    // The next uncounted line opens; this one is gone from "Not counted".
    const next = await screen.findByRole("form", { name: "Count line 2" });
    await userEvent.click(within(next).getByRole("button", { name: "None found" }));
    expect(await screen.findByText(/Every line has a count/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Submit for review" })).toBeEnabled();
    await userEvent.click(screen.getByRole("button", { name: /Counted \(3\)/ }));
    expect(screen.getByText("58 inhaler")).toBeVisible();
    expect(screen.getByText("None found")).toBeVisible();

    await userEvent.click(screen.getByRole("button", { name: "Submit for review" }));
    expect(await screen.findByText(/A reviewer now checks the differences/)).toBeVisible();
  });

  it("offers a lot that is not on the sheet as found stock", async () => {
    signInAs("warehouse", "/inventory/stock-take");
    await openCount(/SC-MAIN-000004/);
    await userEvent.type(screen.getByLabelText(/Scan or type a lot/), "NEW-99{Enter}");
    expect(await screen.findByRole("status")).toHaveTextContent("NEW-99 is not on this sheet");
    await userEvent.click(screen.getByRole("button", { name: "Add as found stock" }));
    const dialog = await screen.findByRole("dialog", { name: "Add found stock" });
    await userEvent.type(within(dialog).getByLabelText("Product"), "para");
    await userEvent.click(
      await within(dialog).findByRole("button", { name: /Paracetamol \(synthetic\)/ }),
    );
    expect(within(dialog).getByLabelText("Lot number")).toHaveValue("NEW-99");
    await userEvent.type(within(dialog).getByLabelText("Expiry date"), "2027-06");
    await userEvent.type(within(dialog).getByLabelText("Quantity found"), "12");
    await userEvent.click(within(dialog).getByRole("button", { name: "Add to count" }));
    await waitFor(() =>
      expect(screen.getByRole("region", { name: "Progress" })).toHaveTextContent(
        "2 of 4 lines counted",
      ),
    );
  });

  it("shows a reviewer the differences, flags and history, and refuses reserved shortfalls", async () => {
    signInAs("headmain", "/inventory/stock-take/");
    await openCount(/SC-MAIN-000003/);
    const figures = screen.getByRole("list", { name: "Review figures" });
    expect(figures).toHaveTextContent("5 of 8 lines differ");
    // No cost reader: no value.
    expect(figures).not.toHaveTextContent("Net value");
    const table = screen.getByRole("table", { name: /expected, counted and difference/ });
    expect(within(table).getByText("Moved since counted")).toBeVisible();
    expect(within(table).getByText("50 short of reserved")).toBeVisible();
    expect(within(table).getByText("Recounted by the same person")).toBeVisible();
    await userEvent.click(within(table).getByRole("button", { name: "History of line 6" }));
    const history = within(table).getByRole("list", { name: "History of line 6" });
    expect(within(history).getAllByRole("listitem")).toHaveLength(2);

    await userEvent.click(screen.getByRole("button", { name: "Short of reserved stock" }));
    expect(within(table).getAllByRole("checkbox")).toHaveLength(1);

    await userEvent.click(screen.getByRole("button", { name: "Approve and post" }));
    const dialog = await screen.findByRole("dialog", { name: /Approve SC-MAIN-000003/ });
    await userEvent.click(within(dialog).getByRole("button", { name: "Approve and post" }));
    expect(within(dialog).getByText(/Every line with a difference needs a reason/)).toBeVisible();
    await userEvent.type(within(dialog).getByLabelText("Reason for all differences"), "Miscount");
    await userEvent.click(within(dialog).getByRole("button", { name: "Approve and post" }));
    expect(await within(dialog).findByText(/reserved for customer orders/)).toBeVisible();
    expect(within(dialog).getByText(/SO-00012/)).toBeVisible();
  });

  it("sends chosen lines back for a recount, warning who counted them", async () => {
    signInAs("director", "/inventory/stock-take/");
    await openCount(/SC-MAIN-000003/);
    expect(screen.getByRole("list", { name: "Review figures" })).toHaveTextContent("Net value");
    const recount = screen.getByRole("button", { name: "Send for recount (0)" });
    expect(recount).toBeDisabled();
    const table = screen.getByRole("table", { name: /expected, counted and difference/ });
    await userEvent.click(within(table).getByRole("checkbox", { name: /line 3 for recount/ }));
    expect(screen.getByText(/counted by Peter Mwangi/)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Send for recount (1)" }));
    await waitFor(() =>
      expect(screen.getByRole("region", { name: "Progress" })).toHaveTextContent(
        "7 of 8 lines counted",
      ),
    );
    expect(screen.getByText("Counting", { selector: ".chip" })).toBeVisible();
  });

  it("lets a reviewer lift the freeze, with a reason", async () => {
    signInAs("headmain", "/inventory/stock-take");
    await openCount(/SC-MAIN-000004/);
    expect(screen.getByRole("button", { name: "Lift freeze" })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Lift freeze" }));
    const dialog = await screen.findByRole("dialog", { name: "Lift the freeze" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Lift freeze" }));
    expect(within(dialog).getByText(/Say why/)).toBeVisible();
    await userEvent.type(within(dialog).getByLabelText("Why lift it now?"), "Urgent order");
    await userEvent.click(within(dialog).getByRole("button", { name: "Lift freeze" }));
    expect(await screen.findByText(/Freeze lifted by Daniel Ouma/)).toBeVisible();
    expect(screen.queryByRole("note")).toBeNull();
  });

  it("shows a posted count as a read-only variance report", async () => {
    signInAs("director", "/inventory/stock-take?status=posted");
    await openCount(/SC-MAIN-000001/);
    expect(screen.getByText(/Approved by Grace Wanjiku/)).toBeVisible();
    const table = screen.getByRole("table", { name: /expected, counted and difference/ });
    expect(within(table).getByText("Broken strips found behind the shelf")).toBeVisible();
    expect(within(table).queryByRole("checkbox")).toBeNull();
    expect(screen.queryByRole("button", { name: /Approve/ })).toBeNull();
    expect(screen.getByRole("link", { name: /See the stock movements/ })).toBeVisible();
  });

  it("starts a count, refusing stock already in an open count", async () => {
    signInAs("headmain", "/inventory/stock-take");
    await userEvent.click(await screen.findByRole("link", { name: "Start count" }));
    expect(await screen.findByRole("heading", { name: "Start a stock count" })).toBeVisible();
    expect(screen.getByLabelText(/Freeze this stock/)).toBeChecked();
    await userEvent.click(screen.getByRole("button", { name: "Start count" }));
    expect(await screen.findByText(/already in another open count/)).toBeVisible();

    await userEvent.click(screen.getByLabelText("Part of the branch"));
    await userEvent.click(screen.getByRole("button", { name: "Start count" }));
    expect(screen.getByText(/Choose at least one location/)).toBeVisible();
    await userEvent.click(await screen.findByLabelText(/MAIN.A1/));
    await userEvent.click(screen.getByRole("button", { name: "Start count" }));
    expect(await screen.findByRole("heading", { level: 1, name: /SC-MAIN-000005/ })).toBeVisible();
    await waitFor(() =>
      expect(screen.getByRole("region", { name: "Progress" })).toHaveTextContent(
        "0 of 4 lines counted",
      ),
    );
  });

  it("lists a waiting count in My Tasks, linking to it", { timeout: 15000 }, async () => {
    signInAs("headmain", "/tasks?type=stock_count");
    // My Tasks gathers every mock store's documents: slower than the default wait.
    const row = (await screen.findAllByTestId("task-row", {}, { timeout: 8000 }))[0]!;
    expect(row).toHaveTextContent("Stock count");
    expect(row).toHaveTextContent("SC-MAIN-000003");
    expect(within(row).getAllByRole("link")[0]).toHaveAttribute(
      "href",
      expect.stringContaining("/inventory/stock-take/"),
    );
  });

  it("lists count postings in Movements, linked to the count", async () => {
    signInAs("headmain", "/inventory/movements?kind=count");
    expect(await screen.findByRole("combobox", { name: "Kind" })).toHaveValue("count");
    const feed = await screen.findByRole("region", { name: "Movements" });
    const link = within(feed).getAllByRole("link", { name: "SC-MAIN-000001" })[0]!;
    await userEvent.click(link);
    expect(await screen.findByRole("heading", { level: 1, name: /SC-MAIN-000001/ })).toBeVisible();
  });
});
