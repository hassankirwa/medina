import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

test("the Products tile opens the catalogue, and search shows stock and batches", async ({
  page,
}) => {
  await signInAs(page, "Grace Wanjiku");
  await page.getByRole("link", { name: "Products" }).click();
  await expect(page).toHaveURL(/\/products$/);
  await expect(page.getByRole("heading", { name: "Products", level: 1 })).toBeVisible();

  await page.getByRole("searchbox", { name: "Search products" }).fill("amox");
  await expect(page).toHaveURL(/q=amox/);
  const table = page.getByRole("table", { name: "Products" });
  await expect(table.getByRole("link")).toHaveCount(1);
  await expect(table.getByText("1,200")).toBeVisible();
  await expectNoHorizontalScroll(page);

  await table.getByRole("link", { name: /Amoxicillin \(synthetic\)/ }).click();
  await expect(page.getByRole("table", { name: /Stock of .* by branch/ })).toContainText("1,200");
  await expect(page.getByRole("table", { name: "Batches in pick order" })).toContainText(
    "SYN-LOT-1",
  );
  await expectNoHorizontalScroll(page);
});

test("two stewards take a record from draft to approved", async ({ page }) => {
  await signInAs(page, "Fatma Ali", "/products/catalogue?collection=ingredients");
  await page.getByRole("link", { name: "New ingredient" }).click();
  await page.getByLabel("Name").fill("Playwrightamycin (synthetic)");
  await page.getByRole("button", { name: "Save draft" }).click();
  await page.getByRole("button", { name: "Submit for review" }).click();
  await expect(page.getByRole("button", { name: "Approve" })).toBeDisabled();
  await expect(page.getByText(/Another steward must review it/)).toBeVisible();
  await expectNoHorizontalScroll(page);

  // The second steward approves Fatma's earlier submission from the queue.
  await page.evaluate(() => window.sessionStorage.clear());
  await signInAs(page, "Omar Said", "/products/review");
  const waiting = page.getByRole("list", { name: /Waiting for you/ });
  await waiting.getByRole("link", { name: /Cetirizine/ }).click();
  await page.getByRole("button", { name: "Approve" }).click();
  await expect(page.getByText(/Approved: in use/)).toBeVisible();
});

test("the catalogue works at every size", async ({ page }) => {
  await signInAs(page, "Fatma Ali", "/products/catalogue");
  await expect(page.getByRole("list", { name: "Records" }).getByRole("link").first()).toBeVisible();
  await page.getByRole("radio", { name: "In review" }).click();
  await expect(page).toHaveURL(/status=in_review/);
  await expectNoHorizontalScroll(page);
  await page.goto("/products/catalogue/formulations/new");
  await expect(page.getByRole("heading", { name: "New formulation" })).toBeVisible();
  await expectNoHorizontalScroll(page);
});
