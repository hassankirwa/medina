import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import { createMockSession } from "../../mocks/mockSession";
import { parseCsv } from "../../mocks/pricing";
import { errorReport, kindOf } from "./priceImport";
import type { PriceImportCheck, PriceImportRow } from "./pricingApi";

function signInAs(persona: string, path: string) {
  window.sessionStorage.setItem("medina.mock.persona", persona);
  window.history.replaceState(null, "", path);
  return render(<App session={createMockSession()} />);
}

// Mombasa (MSA) sells paracetamol at its own 290.00 a box and at the organization's 380.00
// a retail box; its branch cost is 252.96 a box, so its minimum is 278.26. Metronidazole's
// Mombasa minimum is 370.26.
const EDITED = [
  "Code,branch_code,price_level,New price KES,product_name",
  "SKU-000101,MSA,WHOLESALE_BOX,300.00,Paracetamol",
  "SKU-000101,MSA,RETAIL_BOX,380.00,Paracetamol",
  'SKU-000101,MSA,RETAIL_STRIP,"3,40",Paracetamol',
  "SKU-000102,MSA,WHOLESALE_BOX,350.00,Metronidazole",
  "SKU-999999,MSA,WHOLESALE_BOX,150.00,Unknown",
  "SKU-000101,KSM,WHOLESALE_BOX,310.00,Paracetamol",
].join("\r\n");

describe("price list import (B2)", () => {
  it("finance checks an edited file and drafts one request from the rows that change", async () => {
    signInAs("finance", "/products/price-lists");
    await userEvent.click(await screen.findByRole("link", { name: /Import & export/ }));
    await screen.findByRole("heading", { level: 1, name: "Import & export price lists" });
    // Finance may export the organization list, with cost columns.
    const list = await screen.findByLabelText("List");
    expect(
      within(list).getByRole("option", { name: "Organization list (ORG)" }),
    ).toBeInTheDocument();
    expect(screen.getByText(/includes cost, minimum price, markup and margin/)).toBeVisible();

    await userEvent.click(screen.getByRole("button", { name: "Next: upload a file" }));
    const file = new File([EDITED], "mombasa-prices.csv", { type: "text/csv" });
    await userEvent.upload(screen.getByLabelText("Excel or CSV file"), file);
    await userEvent.click(screen.getByRole("button", { name: "Read file" }));
    expect(await screen.findByText("Read OK")).toBeVisible();
    expect(screen.getByText(/6 data rows · list Mombasa/)).toBeVisible();
    // "Code" and "New price KES" are matched by their aliases; the name is ignored.
    expect(screen.getByLabelText("Field for Code")).toHaveValue("product_code");
    expect(screen.getByLabelText("Field for New price KES")).toHaveValue("new_price");
    expect(screen.getByLabelText("Field for product_name")).toHaveValue("");

    await userEvent.click(screen.getByRole("button", { name: "Check rows" }));
    const results = await screen.findByRole("list", { name: "Row results" });
    const tile = (label: string) =>
      within(results).getByText(label).closest("button") as HTMLElement;
    expect(tile("Ready")).toHaveTextContent("1");
    expect(tile("Below minimum")).toHaveTextContent("1");
    expect(tile("No change")).toHaveTextContent("1");
    expect(tile("Error")).toHaveTextContent("3");

    const table = screen.getByRole("table", { name: /Rows of mombasa-prices.csv/ });
    expect(within(table).getByText(/3,40 is not a number: use a dot/)).toBeVisible();
    expect(within(table).getByText("unknown product code SKU-999999")).toBeVisible();
    expect(within(table).getByText(/another list: this file is for MSA/)).toBeVisible();
    expect(within(table).getByText("already the price: left as it is")).toBeVisible();
    expect(
      within(table).getByText("under the minimum 370.26: approval needs the override"),
    ).toBeVisible();

    // Errors and no-change rows must be left out knowingly, and a reason given.
    const create = screen.getByRole("button", { name: /Create price change request · 2 lines/ });
    await userEvent.click(
      screen.getByRole("checkbox", { name: /Leave out 3 rows with errors and 1 with no change/ }),
    );
    expect(create).toBeDisabled();
    await userEvent.click(screen.getByRole("checkbox", { name: /Leave out 3 rows/ }));
    expect(create).toBeDisabled();
    await userEvent.type(screen.getByLabelText("Reason"), "December Mombasa price review");
    expect(create).toBeEnabled();
    await userEvent.click(create);

    // PCR-00009 and 00010 are Mombasa's seeded prices.
    expect(
      await screen.findByRole("heading", { name: "Draft PCR-00011 created with 2 lines" }),
    ).toBeVisible();
    expect(screen.getByText(/No price has changed yet/)).toBeVisible();
    await userEvent.click(screen.getByRole("link", { name: "Open PCR-00011" }));
    await screen.findByRole("heading", { level: 1, name: "Price change request" });
    expect(await screen.findByText(/2 products · imported/)).toBeVisible();
  }, 20_000);

  it("a missing column is named, and choosing it reads the file", async () => {
    signInAs("finance", "/products/price-lists/import");
    await userEvent.click(await screen.findByRole("button", { name: "Next: upload a file" }));
    const file = new File(
      ["Item,Shop,Level,Amount\r\nSKU-000101,MSA,WHOLESALE_BOX,300.00\r\n"],
      "odd.csv",
      { type: "text/csv" },
    );
    await userEvent.upload(screen.getByLabelText("Excel or CSV file"), file);
    await userEvent.click(screen.getByRole("button", { name: "Read file" }));
    const code = await screen.findByLabelText("Column for product_code");
    expect(screen.getAllByText(/choose one of "Item", "Shop", "Level", "Amount"/)).toHaveLength(3);
    await userEvent.type(code, "Item");
    await userEvent.type(screen.getByLabelText("Column for branch_code"), "Shop");
    await userEvent.type(screen.getByLabelText("Column for new_price"), "Amount");
    await userEvent.click(screen.getByRole("button", { name: "Read with these columns" }));
    expect(await screen.findByText("Read OK")).toBeVisible();
    expect(screen.getByLabelText("Field for Item")).toHaveValue("product_code");
    expect(screen.getByLabelText("Field for Level")).toHaveValue("price_level");
  }, 15_000);

  it("a branch head exports the branch's selling prices only", async () => {
    signInAs("head", "/products/price-lists/import");
    await screen.findByRole("heading", { level: 1, name: "Import & export price lists" });
    const list = await screen.findByLabelText("List");
    await waitFor(() =>
      expect(
        within(list)
          .getAllByRole("option")
          .map((o) => o.textContent),
      ).toEqual(["Mombasa branch (MSA)"]),
    );
    expect(screen.getByText("Your file holds selling prices only.")).toBeVisible();
    expect(screen.queryByRole("navigation", { name: "Steps" })).toBeNull();
    expect(screen.getByRole("button", { name: /Export Mombasa branch prices/ })).toBeVisible();
  });
});

describe("import helpers", () => {
  const row = (r: Partial<PriceImportRow>): PriceImportRow => ({
    row: 2,
    product_code: "SKU-000101",
    price_level: "WHOLESALE_BOX",
    new_price_text: "300.00",
    result: "ok",
    notes: [],
    ...r,
  });

  it("splits Ok rows by the minimum and the margin flag", () => {
    expect(kindOf(row({}))).toBe("ready");
    expect(kindOf(row({ figures: { below_minimum: true } }))).toBe("below");
    // No cost to check against needs the override too.
    expect(kindOf(row({ figures: { below_minimum: null } }))).toBe("below");
    expect(kindOf(row({ figures: { below_minimum: false, margin_flagged: true } }))).toBe(
      "flagged",
    );
    expect(kindOf(row({ result: "no_change" }))).toBe("no_change");
    expect(kindOf(row({ result: "error" }))).toBe("error");
  });

  it("reports the rows left out as CSV, quoting commas", () => {
    const check = {
      rows: [
        row({}),
        row({ row: 3, new_price_text: "3,40", result: "error", notes: ["not a number", "x"] }),
        row({ row: 4, result: "no_change", notes: ["already the price"] }),
      ],
    } as PriceImportCheck;
    expect(parseCsv(errorReport(check))).toEqual([
      ["row", "product_code", "price_level", "new_price", "result", "notes"],
      ["3", "SKU-000101", "WHOLESALE_BOX", "3,40", "error", "not a number; x"],
      ["4", "SKU-000101", "WHOLESALE_BOX", "300.00", "no change", "already the price"],
    ]);
  });
});
