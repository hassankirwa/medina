import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

test("a head of branch writes off damaged stock and reverses it", async ({ page }) => {
  await signInAs(page, "Mary Achieng", "/inventory/adjustments");
  await expect(page.getByRole("heading", { name: "Stock adjustments", level: 1 })).toBeVisible();
  await expectNoHorizontalScroll(page);

  await page.getByLabel("Find a product to adjust").fill("amox");
  await page
    .getByRole("list", { name: "Products to adjust" })
    .getByRole("link", { name: /Amoxicillin/ })
    .click();
  await expect(page.getByRole("heading", { name: "Stock adjustment", level: 1 })).toBeVisible();
  // A head of branch reads no cost: value at cost is for finance (BD-43).
  await expect(page.getByText("Shown to finance only").first()).toBeVisible();
  await expect(page.getByText(/Arrives with uploads/)).toBeVisible();

  await page.getByRole("radio", { name: /Damaged/ }).click();
  const batch = page.getByLabel("Batch");
  await expect(batch.locator("option", { hasText: "SYN-LOT-1" })).toHaveCount(1);
  await batch.selectOption({
    label: (await batch.locator("option", { hasText: "SYN-LOT-1" }).textContent()) ?? "",
  });
  await page.getByRole("button", { name: "Increase" }).click();
  await expect(page.getByText(/240 → 238/)).toBeVisible();
  await page.getByLabel("Note").fill("Cartons crushed during unloading");
  await expectNoHorizontalScroll(page);
  await page.getByRole("button", { name: "Post adjustment" }).click();
  await expect(page.getByText(/Posted as #00013/)).toBeVisible();

  await page.getByRole("link", { name: "All adjustments" }).click();
  const list = page.getByRole("list", { name: "Adjustments" });
  await list.getByRole("button", { name: /#00013/ }).click();
  await page.getByRole("button", { name: "Reverse" }).click();
  await page.getByLabel("Why reverse it?").fill("Counted the wrong carton");
  await page.getByRole("button", { name: "Post reversal" }).click();
  await expect(list.locator(".chip", { hasText: "Reversed" })).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("someone who only reads stock sees adjustments but cannot post", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/inventory/adjustments");
  await expect(page.getByRole("heading", { name: "Stock adjustments", level: 1 })).toBeVisible();
  await expect(page.getByLabel("Find a product to adjust")).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});
