import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Products catalogue (design 1) and product detail (design 2), in mock mode.

test("the catalogue keeps its tab and filters in the URL at every size", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/products");
  const table = page.getByRole("table", { name: "Products" });
  await expect(table.getByRole("link", { name: /Paracetamol/ })).toBeVisible();
  // The director approves prices, so reads stock value at cost (BD-43).
  await expect(page.getByRole("list", { name: "Summary" })).toContainText("KES 14,402.60");
  await expectNoHorizontalScroll(page);

  await page.getByRole("radio", { name: /Low stock/ }).click();
  await expect(page).toHaveURL(/view=low/);
  await expect(table.getByRole("link")).toHaveCount(1);

  await page.getByRole("radio", { name: /All products/ }).click();
  await page.getByRole("combobox", { name: "Category" }).selectOption({
    label: "Respiratory (synthetic)",
  });
  await expect(page).toHaveURL(/category=/);
  await expect(table.getByRole("link")).toHaveCount(1);
  await expect(table.getByRole("link", { name: /Salbutamol/ })).toBeVisible();
  await expectNoHorizontalScroll(page);

  // A reload keeps the view.
  await page.reload();
  await expect(page.getByRole("table", { name: "Products" }).getByRole("link")).toHaveCount(1);
});

test("a product shows stock by branch, batches in pick order and its movements", async ({
  page,
}) => {
  await signInAs(page, "Grace Wanjiku", "/products?q=para");
  await page
    .getByRole("table", { name: "Products" })
    .getByRole("link", { name: /Paracetamol/ })
    .click();
  await expect(page.getByRole("heading", { level: 1, name: /Paracetamol/ })).toBeVisible();
  // The director approves prices; finance proposes them (BD-42).
  await expect(page.getByRole("link", { name: /Change price/ })).toHaveCount(0);
  await expect(page.getByRole("region", { name: "Pricing" })).toContainText("Wholesale (per box)");
  await expectNoHorizontalScroll(page);

  // Stock by branch, batches and movements live in Inventory (plan `inventory-module`).
  await page.getByRole("link", { name: "View stock in Inventory →" }).click();
  await expect(page).toHaveURL(/\/inventory\/p\//);
  await expect(page.getByRole("table", { name: /Stock of .* by branch/ })).toContainText(
    "Below reorder level · top up 450",
  );
  await expect(page.getByRole("table", { name: "Batches in pick order" })).toContainText(
    "1st · FEFO",
  );
  await expect(page.getByRole("list", { name: "Movements" })).toContainText("damaged in handling");
  await expectNoHorizontalScroll(page);
});

test("a head of branch sets a reorder rule at their branch", async ({ page }) => {
  await signInAs(page, "Mary Achieng", "/products?q=amox");
  await page
    .getByRole("table", { name: "Products" })
    .getByRole("link", { name: /Amoxicillin/ })
    .click();
  // Reorder rules live with the stock, in Inventory.
  await page.getByRole("link", { name: "View stock in Inventory →" }).click();
  await page.getByRole("button", { name: "Set reorder rule at Mombasa branch" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Reorder at (capsule)").fill("10");
  await dialog.getByLabel("Maximum (capsule)").fill("60");
  await expectNoHorizontalScroll(page);
  await dialog.getByRole("button", { name: "Save rule" }).click();
  await expect(dialog).toBeHidden();
  await expect(
    page.getByRole("button", { name: "Change reorder rule at Mombasa branch" }),
  ).toBeVisible();
  await expect(page.getByRole("table", { name: /Stock of .* by branch/ })).toContainText("60");
});

test("sections waiting for later modules say so", async ({ page }) => {
  await signInAs(page, "Brian Kiptoo", "/products/categories");
  await expect(page.getByRole("heading", { name: "Categories & units" })).toBeVisible();
  await expect(page.getByText("Arrives with catalogue settings")).toBeVisible();
  await expect(
    page.getByRole("navigation", { name: "Catalogue tools" }).getByRole("link", { name: "Import" }),
  ).toBeVisible();
  await expectNoHorizontalScroll(page);
});
