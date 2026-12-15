import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Prices, costs and margins on the products screens (BD-04, BD-07, BD-43), in mock mode.

test("finance sees cost, wholesale and a flagged margin in the catalogue", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/products");
  const table = page.getByRole("table", { name: "Products" });
  const para = table.getByRole("row").filter({ hasText: "Paracetamol" });
  await expect(para).toContainText("KES 320.00");
  await expect(para).toContainText("KES 248.00");
  await expect(para).toContainText("22.5%");
  const metro = table.getByRole("row").filter({ hasText: "Metronidazole" });
  await expect(metro).toContainText("8.33%");
  await expect(metro.getByRole("img", { name: "Under the margin threshold" })).toBeVisible();
  await expect(page.getByRole("list", { name: "Summary" })).toContainText("Stock value (cost)");
  await expectNoHorizontalScroll(page);
});

test("a product's pricing panel, Pricing tab and change link", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/products?q=para");
  await page
    .getByRole("table", { name: "Products" })
    .getByRole("link", { name: /Paracetamol/ })
    .click();
  await expect(page.getByRole("heading", { level: 1, name: /Paracetamol/ })).toBeVisible();

  const panel = page.getByRole("region", { name: "Pricing" });
  await expect(panel).toContainText("Last receipt cost (GRN-00202)");
  await expect(panel).toContainText("Weighted-average cost");
  await expect(panel).toContainText("Retail (per strip)");
  await expect(page.getByRole("list", { name: "Summary" })).toContainText(
    "margin on cost KES 248.00",
  );
  await expect(page.getByRole("link", { name: /Change price/ })).toHaveAttribute(
    "href",
    /\/products\/p\/[^/]+\/price-change\/new$/,
  );
  await expectNoHorizontalScroll(page);

  await page
    .getByRole("navigation", { name: "Product sections" })
    .getByRole("link", { name: "Pricing" })
    .click();
  await expect(page).toHaveURL(/tab=pricing/);
  await expect(page.getByRole("table", { name: /Prices of SKU-000101, as of/ })).toContainText(
    "Scheduled",
  );
  await expect(page.getByRole("list", { name: "Price history of SKU-000101" })).toContainText(
    "KES 300.00",
  );
  await expectNoHorizontalScroll(page);
});

test("batches show value at cost to finance", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/inventory/batches");
  await expect(page.getByRole("region", { name: "Value at cost" })).toContainText(
    "All stock on hand",
  );
  const row = page.getByRole("row").filter({ hasText: "SYN-MT-2310" });
  await expect(row).toContainText("KES 99.00");
  await expectNoHorizontalScroll(page);
});

test("those who quote see prices, never cost", async ({ page }) => {
  await signInAs(page, "Mary Achieng", "/products?q=para");
  const table = page.getByRole("table", { name: "Products" });
  await expect(table.getByRole("columnheader", { name: "Wholesale" })).toBeVisible();
  await expect(table.getByRole("columnheader", { name: "Margin" })).toHaveCount(0);
  await table.getByRole("link", { name: /Paracetamol/ }).click();
  const panel = page.getByRole("region", { name: "Pricing" });
  await expect(panel).toContainText("Wholesale (per box)");
  await expect(panel).not.toContainText("Last receipt cost");
  await expectNoHorizontalScroll(page);
});
