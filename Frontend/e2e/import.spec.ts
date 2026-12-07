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
