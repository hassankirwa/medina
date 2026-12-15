import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

test("the Inventory tile opens the overview, and a figure leads to the stock and a product", async ({
  page,
  isMobile,
}) => {
  await signInAs(page, "Grace Wanjiku");
  await page.getByRole("link", { name: "Inventory" }).click();
  await expect(page).toHaveURL(/\/inventory$/);
  await expect(page.getByRole("heading", { name: "Inventory", level: 1 })).toBeVisible();
  const figures = page.getByRole("list", { name: "Stock figures" });
  await expect(figures).toBeVisible();
  await expect(page.getByRole("region", { name: "Needs attention" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Ledger check" })).toContainText("Balanced");
  await expectNoHorizontalScroll(page);

  await figures.getByRole("link", { name: /Below reorder level/ }).click();
  await expect(page).toHaveURL(/\/inventory\/stock\?.*status=below_reorder/);
  await expect(page.getByRole("heading", { name: "Stock on hand", level: 1 })).toBeVisible();
  // A table on wider screens, cards on a phone; both open the product's stock.
  const row = isMobile
    ? page.getByRole("link", { name: /To sell/ }).first()
    : page.getByRole("table", { name: "Stock on hand by product" }).getByRole("link").first();
  await expect(row).toBeVisible();
  await expectNoHorizontalScroll(page);
  await row.click();
  await expect(page).toHaveURL(/\/inventory\/p\//);
  await expect(page.getByRole("table", { name: /Stock of .* by branch/ })).toBeVisible();
  await expect(page.getByRole("list", { name: "Movements" })).toBeVisible();
});

test("movements filter by kind and open a posting with its lines", async ({ page, isMobile }) => {
  // The mock ledger's adjustments are at Mombasa, Mary's branch.
  await signInAs(page, "Mary Achieng", "/inventory/movements");
  await expect(page.getByRole("heading", { name: "Stock movements", level: 1 })).toBeVisible();
  await page.getByRole("combobox", { name: "Kind" }).selectOption("adjustment");
  await expect(page).toHaveURL(/kind=adjustment/);
  const feed = page.getByRole("region", { name: "Movements" });
  // The posting number in the table; the whole card on a phone.
  await feed
    .getByRole("button", { name: isMobile ? /^#\d{5}/ : /^#\d{5}$/ })
    .first()
    .click();
  const drawer = page.getByRole("dialog", { name: /Posting #\d{5}/ });
  await expect(drawer.getByRole("list", { name: "Lines" })).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("old Products stock links land in Inventory", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/products/batches?view=quarantine");
  await expect(page).toHaveURL(/\/inventory\/batches\?view=quarantine/);
  await expect(page.getByRole("heading", { name: "Batches & expiry", level: 1 })).toBeVisible();
});
