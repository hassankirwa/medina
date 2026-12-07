import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";

function signInAs(persona: string, path: string) {
  cleanup(); // one signed-in app at a time
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

// Synthetic rows: one mapped form (Tablet), one unmapped (Caps), one without a strength.
const CSV =
  "Product / SKU,generic_name (INN),strength_value,strength_unit,dosage_form\n" +
  "Testamol 500mg Tabs,Testamol,500,MG,Tablet\n" +
  "Testamol 250mg Caps,Testamol,250,MG,Caps\n" +
  "Nostrength Tabs,Nostrength,,,Tablet\n";
const file = () => new File([CSV], "synthetic.csv", { type: "text/csv" });

async function upload() {
  await userEvent.upload(await screen.findByLabelText("CSV file"), file());
  await userEvent.click(screen.getByRole("button", { name: "Upload" }));
  return screen.findByRole("heading", { level: 1, name: "synthetic.csv" });
}

describe("catalogue import (Products → Import)", () => {
  it("is a tab of Products for catalogue editors, not a workspace module", async () => {
    signInAs("buyer", "/workspace");
    const grid = await screen.findByRole("list", { name: "Modules" });
    expect(within(grid).queryByRole("link", { name: "Data Import" })).toBeNull();
    await userEvent.click(within(grid).getByRole("link", { name: "Products" }));
    const nav = await screen.findByRole("navigation", { name: "Catalogue tools" });
    await userEvent.click(within(nav).getByRole("link", { name: "Import" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Import" })).toBeVisible();
  });

  it("sends the old Data Import address to Products → Import", async () => {
    signInAs("buyer", "/m/data-import");
    expect(await screen.findByRole("heading", { level: 1, name: "Import" })).toBeVisible();
  });

  it("keeps import from users without import permissions", async () => {
    signInAs("director", "/products/import");
    expect(
      await screen.findByRole("heading", { name: "No access to catalogue import" }),
    ).toBeVisible();
    expect(screen.queryByRole("navigation", { name: "Catalogue tools" })).toBeNull();
  });

  it("uploads, reads, and opens the existing run for the same file", async () => {
    signInAs("buyer", "/products/import");
    await upload();
    await userEvent.click(screen.getByRole("button", { name: "Read the rows" }));
    expect(await screen.findByRole("heading", { name: "What reading found" })).toBeVisible();
    expect(screen.getByText("“Caps”")).toBeVisible();
    expect(screen.getByRole("button", { name: /No strength 1/ })).toBeVisible();

    const nav = screen.getByRole("navigation", { name: "Catalogue tools" });
    await userEvent.click(within(nav).getByRole("link", { name: "Import" }));
    await upload();
    expect(screen.getByText(/uploaded before, so this is its existing run/)).toBeVisible();
  });

  it("maps a wording with four eyes, then drafts, submits and approves in the background", async () => {
    // The head of main may approve mappings, but not their own.
    signInAs("headmain", "/products/import");
    await upload();
    await userEvent.click(screen.getByRole("button", { name: "Read the rows" }));
    await userEvent.click(await screen.findByRole("link", { name: "Map it" }));

    expect(await screen.findByLabelText("Wording in the file")).toHaveValue("Caps");
    await userEvent.selectOptions(screen.getByLabelText("Dosage form"), "capsule");
    await userEvent.click(screen.getByRole("button", { name: "Propose" }));
    const waiting = await screen.findByRole("list", { name: "Waiting for approval" });
    expect(await within(waiting).findByText("Someone else must approve it.")).toBeVisible();
    expect(within(waiting).queryByRole("button", { name: "Approve" })).toBeNull();

    // Another head of branch approves it.
    signInAs("head", "/products/import/mappings");
    const list = await screen.findByRole("list", { name: "Waiting for approval" });
    await userEvent.click(within(list).getByRole("button", { name: "Approve" }));
    await waitFor(() =>
      expect(screen.getByRole("list", { name: "Approved" })).toHaveTextContent("“Caps”"),
    );

    // Back to the run: read again, then draft and submit.
    signInAs("headmain", "/products/import");
    await userEvent.click(await screen.findByRole("link", { name: /synthetic\.csv/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Read again" }));
    await waitFor(() =>
      expect(screen.getByText("Ready", { selector: "dt" }).nextElementSibling).toHaveTextContent(
        "2",
      ),
    );
    await userEvent.click(screen.getByRole("button", { name: "Make drafts" }));
    await userEvent.click(
      within(await screen.findByRole("dialog")).getByRole("button", { name: "Make drafts" }),
    );
    expect(
      await screen.findByRole("heading", { name: "Drafts made" }, { timeout: 5000 }),
    ).toBeVisible();
    await userEvent.click(await screen.findByRole("button", { name: "Submit drafts for review" }));
    expect(await screen.findByText(/submitted\./, {}, { timeout: 5000 })).toBeVisible();
  });
});
