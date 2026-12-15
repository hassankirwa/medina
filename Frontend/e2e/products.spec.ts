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
  await page.getByRole("link", { name: "View stock in Inventory →" }).click();
  await expect(page.getByRole("table", { name: /Stock of .* by branch/ })).toContainText("1,200");
  await expect(page.getByRole("table", { name: "Batches in pick order" })).toContainText(
    "SYN-LOT-1",
  );
  await expectNoHorizontalScroll(page);
});

// Maker and checker are two tests: every page load reseeds the mock data, so they share
// nothing, and each sign-in is two full page loads. As one test, four cold loads ran past
// the 30 s budget on a busy machine even though every step passed.
test("the head of main drafts and submits a record, and can't approve it", async ({ page }) => {
  await signInAs(page, "Daniel Ouma", "/products/catalogue?collection=ingredients");
  await page.getByRole("link", { name: "New ingredient" }).click();
  await page.getByLabel("Name").fill("Playwrightamycin (synthetic)");
  await page.getByRole("button", { name: "Save draft" }).click();
  await page.getByRole("button", { name: "Submit for review" }).click();
  await expect(page.getByRole("button", { name: "Approve" })).toBeDisabled();
  await expect(page.getByText(/Someone else must review it/)).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("the head of main approves procurement's submission from the review queue", async ({
  page,
}) => {
  // Cetirizine is seeded in review, drafted and submitted by the buyer.
  await signInAs(page, "Daniel Ouma", "/products/review");
  const waiting = page.getByRole("list", { name: /Waiting for you/ });
  await waiting.getByRole("link", { name: /Cetirizine/ }).click();
  await page.getByRole("button", { name: "Approve" }).click();
  await expect(page.getByText(/Approved: in use/)).toBeVisible();
});

test("the catalogue works at every size", async ({ page }) => {
  await signInAs(page, "Brian Kiptoo", "/products/catalogue");
  await expect(page.getByRole("list", { name: "Records" }).getByRole("link").first()).toBeVisible();
  await page.getByRole("radio", { name: "In review" }).click();
  await expect(page).toHaveURL(/status=in_review/);
  await expectNoHorizontalScroll(page);
  await page.goto("/products/catalogue/formulations/new");
  await expect(page.getByRole("heading", { name: "New formulation" })).toBeVisible();
  await expectNoHorizontalScroll(page);
});
