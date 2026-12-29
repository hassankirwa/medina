import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

const CSV =
  "Product / SKU,generic_name (INN),strength_value,strength_unit,dosage_form\n" +
  "Testamol 500mg Tabs,Testamol,500,MG,Tablet\n" +
  "Testamol 250mg Caps,Testamol,250,MG,Caps\n";

test("catalogue import is a Products tab and works at every size", async ({ page }) => {
  await signInAs(page, "Brian Kiptoo", "/products/import");
  await expect(page.getByRole("heading", { name: "Import", level: 1 })).toBeVisible();
  await expectNoHorizontalScroll(page);

  await page.getByLabel("File holds").selectOption({ label: "Product list" });
  await page.getByLabel("CSV file").setInputFiles({
    name: "synthetic.csv",
    mimeType: "text/csv",
    buffer: Buffer.from(CSV),
  });
  await page.getByRole("button", { name: "Upload" }).click();
  await page.getByRole("button", { name: "Read the rows" }).click();
  await expect(page.getByRole("heading", { name: "What reading found" })).toBeVisible();
  await expect(page.getByText("“Caps”")).toBeVisible();
  await expectNoHorizontalScroll(page);

  await page.getByRole("link", { name: "Map it" }).click();
  await expect(page.getByLabel("Wording in the file")).toHaveValue("Caps");
  await expectNoHorizontalScroll(page);
});

test("a filled-in product template reads at every size", async ({ page }) => {
  await signInAs(page, "Brian Kiptoo", "/products/import");
  await page.getByLabel("Excel or CSV file").setInputFiles({
    name: "products.csv",
    mimeType: "text/csv",
    buffer: Buffer.from(
      "Item code,BRAND NAME,GENERIC NAME,STRENGTH,Form,Sold by the,Pieces in each,One piece is a,Manufacturer,Main supplier\n" +
        "EXAMPLE 1,Panadol,Paracetamol,500 mg,Tablet,Box,100,Tablet,Example Maker,Example Supplier\n" +
        "SYN-1,Synbrand,Testamol,500 mg,Tablet,Box,100,Tablet,Synthetic Labs,Synthetic Supplies\n",
    ),
  });
  await page.getByRole("button", { name: "Upload" }).click();
  await page.getByRole("button", { name: "Read the rows" }).click();
  await expect(page.getByRole("button", { name: /^Example row/ })).toBeVisible();
  await expect(page.getByText("Suppliers linked")).toBeVisible();
  await expectNoHorizontalScroll(page);

  await page.getByRole("button", { name: "Make drafts" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Make drafts" }).click();
  await expect(page.getByRole("heading", { name: "Drafts made" })).toBeVisible();
  await expect(page.getByText(/1 stock item · 1 pack size/).first()).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("the template's forms are proposed together at every size", async ({ page }) => {
  await signInAs(page, "Brian Kiptoo", "/products/import/mappings");
  await expect(page.getByRole("heading", { name: "Forms in the product template" })).toBeVisible();
  await expectNoHorizontalScroll(page);
  await page.getByRole("button", { name: "Propose all 22" }).click();
  await expect(page.getByText(/All proposed/)).toBeVisible();
  await expectNoHorizontalScroll(page);
});
