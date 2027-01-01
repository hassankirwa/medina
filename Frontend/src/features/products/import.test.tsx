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
  await userEvent.click(await screen.findByText("Other file types"));
  await userEvent.click(screen.getByRole("button", { name: "Product list" }));
  await userEvent.upload(screen.getByLabelText("CSV file"), file());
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

    // Another head of branch finds it from the import page, and approves it.
    signInAs("head", "/products/import");
    await userEvent.click(
      await screen.findByRole("link", { name: "Dosage-form mappings to approve (1)" }),
    );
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

  // Synthetic rows: ready, ready with an unknown supplier, an example, an unknown form.
  const TEMPLATE =
    "Item code,BRAND NAME,GENERIC NAME,STRENGTH,Form,Sold by the,Pieces in each,One piece is a,Manufacturer,Main supplier\n" +
    "EXAMPLE 1,Panadol,Paracetamol,500 mg,Tablet,Box,100,Tablet,Example Maker,Example Supplier\n" +
    "SYN-1,Synbrand,Testamol,500 mg,Tablet,Box,100,Tablet,Synthetic Labs,Synthetic Supplies\n" +
    "SYN-2,Synbrand,Testamol,250 mg,Tablet,Box,100,Tablet,Synthetic Labs,Unknown Supplies\n" +
    "SYN-3,Synpaste,Testamol,1%,Paste,Tube,1,Tube,,\n";

  async function uploadTemplate() {
    expect(
      await screen.findByRole("heading", { name: "Upload the product template" }),
    ).toBeVisible();
    expect(screen.getByRole("button", { name: "Download template" })).toBeVisible();
    await userEvent.upload(
      screen.getByLabelText("Excel or CSV file"),
      new File([TEMPLATE], "products.csv", { type: "text/csv" }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Upload" }));
  }

  it("takes a product template to linked suppliers in three presses", async () => {
    signInAs("buyer", "/products/import");
    await uploadTemplate(); // 1: read at once
    expect(await screen.findByText(/^2 ready\. 2 not: fix them in your file/)).toBeVisible();
    expect(screen.getByRole("button", { name: /^Example row/ })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Read the rows" })).toBeNull();
    const rows = await screen.findByRole("table", { name: "Rows of products.csv" });
    expect(within(rows).getAllByRole("row")[1]).toHaveTextContent(/^2EXAMPLE 1/);

    await userEvent.click(screen.getByRole("button", { name: "Create 2 products" })); // 2
    // Sent for approval without another press; the buyer can't approve.
    expect(
      await screen.findByText(/2 stock items · 2 pack sizes submitted/, {}, { timeout: 8000 }),
    ).toBeVisible();
    expect(await screen.findByText(/^Waiting for a second person to approve/)).toBeVisible();
    expect(screen.queryByRole("button", { name: /Approve|Send for approval|Link/ })).toBeNull();

    signInAs("head", "/products/import");
    await userEvent.click(await screen.findByRole("link", { name: /products\.csv/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Approve" })); // 3
    expect(
      await screen.findByText(/^1 item linked to a supplier/, {}, { timeout: 8000 }),
    ).toBeVisible();
    expect(await screen.findByText(/^Done\. The products are approved/)).toBeVisible();
    // Someone who may not keep suppliers has nothing left to press.
    expect(screen.queryByRole("button", { name: /Link suppliers|^Approve/ })).toBeNull();

    signInAs("buyer", "/products/import");
    await userEvent.click(await screen.findByRole("link", { name: /products\.csv/ }));
    await userEvent.click(await screen.findByText("1 not linked: settle them and link again"));
    expect(screen.getByText(/Row 4, SYN-2 · “Unknown Supplies”/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Link suppliers again" })).toBeVisible();
  }, 30_000);

  it("never offers approval to whoever created the products", async () => {
    signInAs("superadmin", "/products/import");
    await uploadTemplate();
    await userEvent.click(await screen.findByRole("button", { name: "Create 2 products" }));
    expect(
      await screen.findByText(/You can't approve products you created/, {}, { timeout: 8000 }),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
  }, 20_000);

  it("keeps the other lists and the mappings out of the way", async () => {
    signInAs("headmain", "/products/import");
    await screen.findByRole("heading", { name: "Upload the product template" });
    expect(screen.getByText("Other file types").closest("details")).not.toHaveAttribute("open");
    await screen.findByText("No files yet");
    expect(screen.queryByRole("link", { name: /mappings/ })).toBeNull();

    await userEvent.click(screen.getByText("Other file types"));
    await userEvent.click(screen.getByRole("button", { name: "Manufacturer list" }));
    expect(screen.getByRole("heading", { name: "Upload a manufacturer list" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Download template" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Back to the product template" }));
    expect(screen.getByLabelText("Excel or CSV file")).toBeVisible();
  });

  it("asks for a mapping only for a form the template does not have", async () => {
    signInAs("buyer", "/products/import");
    await uploadTemplate();
    expect(await screen.findByText("“Paste”")).toBeVisible();
    expect(screen.queryByText("“Tablet”")).toBeNull();
    expect(screen.getByRole("button", { name: "Check again" })).toBeVisible();
  });
});
