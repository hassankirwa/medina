import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

test("batches and expiry: counts, URL-held filter, table and chart", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/products/batches");
  await expect(page.getByRole("heading", { name: "Batches & expiry", level: 1 })).toBeVisible();

  const counts = page.getByRole("region", { name: "Batch counts" });
  await expect(counts.getByRole("button", { name: /Expired: blocked from sale/ })).toContainText(
    "1",
  );
  const table = page.getByRole("table", { name: /All short-dated/ });
  await expect(table.getByText("SYN-EXP-01")).toBeVisible();
  await expect(page.getByRole("list", { name: "Quantity expiring by month" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Rules in force" })).toBeVisible();
  await expectNoHorizontalScroll(page);

  await counts.getByRole("button", { name: /In quarantine/ }).click();
  await expect(page).toHaveURL(/view=quarantine/);
  await expect(
    page.getByRole("table", { name: /Quarantine/ }).getByText("SYN-QA-02"),
  ).toBeVisible();
  await expect(page.getByRole("table", { name: /Quarantine/ }).getByText("SYN-ORS-12")).toHaveCount(
    0,
  );

  await page.reload();
  await expect(
    page
      .getByRole("navigation", { name: "Expiry filter" })
      .getByRole("link", { name: "Quarantine" }),
  ).toHaveAttribute("aria-current", "page");
  await expectNoHorizontalScroll(page);
});

test("mobile lookup: search, stock by branch, pick first, recently viewed", async ({ page }) => {
  await signInAs(page, "Mary Achieng", "/products/lookup");
  await expect(page.getByRole("heading", { name: "Product lookup" })).toBeVisible();
  await page.getByRole("searchbox", { name: "Search products" }).fill("amox");
  await expect(page).toHaveURL(/q=amox/);
  await page
    .getByRole("region", { name: "Search results" })
    .getByRole("link", { name: /Amoxicillin \(synthetic\)/ })
    .click();

  const card = page.getByRole("article", { name: /Amoxicillin \(synthetic\)/ });
  await expect(card.getByRole("list", { name: "Stock by branch" })).toContainText("Mombasa branch");
  await expect(card.getByText(/SYN-ORS-12 · exp/)).toBeVisible();
  await expect(
    page.getByRole("region", { name: "Actions" }).getByRole("link", { name: "Adjust" }),
  ).toBeVisible();
  await expectNoHorizontalScroll(page);

  await page.getByRole("link", { name: "Back to results" }).click();
  await expect(
    page
      .getByRole("region", { name: "Recently viewed" })
      .getByRole("link", { name: /Amoxicillin/ }),
  ).toBeVisible();
  await expectNoHorizontalScroll(page);
});
