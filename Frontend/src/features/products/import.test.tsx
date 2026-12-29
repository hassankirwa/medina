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
  await userEvent.selectOptions(await screen.findByLabelText("File holds"), "Product list");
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

  it("takes a filled-in product template to linked suppliers", async () => {
    // Synthetic rows: ready, ready with an unknown supplier, an example, a form to map.
    const template =
      "Item code,BRAND NAME,GENERIC NAME,STRENGTH,Form,Sold by the,Pieces in each,One piece is a,Manufacturer,Main supplier\n" +
      "EXAMPLE 1,Panadol,Paracetamol,500 mg,Tablet,Box,100,Tablet,Example Maker,Example Supplier\n" +
      "SYN-1,Synbrand,Testamol,500 mg,Tablet,Box,100,Tablet,Synthetic Labs,Synthetic Supplies\n" +
      "SYN-2,Synbrand,Testamol,250 mg,Tablet,Box,100,Tablet,Synthetic Labs,Unknown Supplies\n" +
      "SYN-3,Syngel,Testamol,1%,Gel,Tube,1,Tube,,\n";
    signInAs("superadmin", "/products/import");
    expect(await screen.findByLabelText("File holds")).toHaveValue("product_template");
    expect(screen.getByRole("button", { name: "Download template" })).toBeVisible();
    await userEvent.upload(
      screen.getByLabelText("Excel or CSV file"),
      new File([template], "products.csv", { type: "text/csv" }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Upload" }));
    await userEvent.click(await screen.findByRole("button", { name: "Read the rows" }));
    expect(await screen.findByRole("button", { name: /^Example row/ })).toBeVisible();
    const rows = screen.getByRole("table", { name: "Rows of products.csv" });
    expect(within(rows).getAllByRole("row")[1]).toHaveTextContent(/^2EXAMPLE 1/);

    await userEvent.click(screen.getByRole("button", { name: "Make drafts" }));
    await userEvent.click(
      within(await screen.findByRole("dialog")).getByRole("button", { name: "Make drafts" }),
    );
    await userEvent.click(
      await screen.findByRole("button", { name: "Submit drafts for review" }, { timeout: 5000 }),
    );
    expect(
      await screen.findByText(/2 stock items · 2 pack sizes submitted/, {}, { timeout: 5000 }),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Link suppliers" })).toBeNull();

    // The drafter's own approval approves nothing, so it is still the next step.
    await userEvent.click(screen.getByRole("button", { name: "Approve drafts" }));
    expect(await screen.findByText(/Nothing new approved/, {}, { timeout: 5000 })).toBeVisible();
    expect(screen.getByText(/^Next: a second person approves/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Link suppliers" })).toBeNull();

    // A second person approves; they may not keep suppliers.
    signInAs("head", "/products/import");
    await userEvent.click(await screen.findByRole("link", { name: /products\.csv/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Approve drafts" }));
    expect(await screen.findByText(/pack sizes approved/, {}, { timeout: 5000 })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Link suppliers" })).toBeNull();

    signInAs("buyer", "/products/import");
    await userEvent.click(await screen.findByRole("link", { name: /products\.csv/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Link suppliers" }));
    expect(
      await screen.findByText(/^1 item linked to a supplier/, {}, { timeout: 5000 }),
    ).toBeVisible();
    await userEvent.click(screen.getByText("1 not linked: settle them and link again"));
    expect(screen.getByText(/Row 4, SYN-2 · “Unknown Supplies”/)).toBeVisible();
    expect(await screen.findByRole("button", { name: "Link again" })).toBeVisible();
  }, 20_000);

  it("proposes the template's forms together and approves them together", async () => {
    signInAs("buyer", "/products/import/mappings");
    // "Tablet" has a mapping already.
    await userEvent.click(await screen.findByRole("button", { name: "Propose all 22" }));
    expect(await screen.findByText(/All proposed/)).toBeVisible();
    expect(screen.getByRole("heading", { name: "Waiting for approval (22)" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /Approve all/ })).toBeNull();

    signInAs("head", "/products/import/mappings");
    await userEvent.click(await screen.findByRole("button", { name: "Approve all 22" }));
    expect(await screen.findByRole("heading", { name: "Approved (23)" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /Approve all/ })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Forms in the product template" })).toBeNull();
  });
});
