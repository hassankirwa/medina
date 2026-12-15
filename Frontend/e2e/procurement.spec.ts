import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

test("the Procurement tile opens purchase orders, with coming-later tabs labelled", async ({
  page,
}) => {
  await signInAs(page, "Brian Kiptoo");
  await page.getByRole("link", { name: "Procurement" }).click();
  await expect(page).toHaveURL(/\/procurement$/);
  await expect(page.getByRole("heading", { name: "Purchase orders", level: 1 })).toBeVisible();
  const nav = page.getByRole("navigation", { name: "Procurement" });
  await expect(nav.getByText("Planning")).toBeVisible();
  await expect(nav.getByRole("link", { name: /Planning/ })).toHaveCount(0);
  await expectNoHorizontalScroll(page);

  await page.getByRole("link", { name: /PO-00003/ }).click();
  await expect(page.getByRole("table", { name: "Order items" })).toContainText("Amoxicillin");
  await expectNoHorizontalScroll(page);
});

test("a new order is delivered to the main warehouse only", async ({ page }) => {
  await signInAs(page, "Brian Kiptoo", "/procurement/orders/new");
  await expect(page.getByRole("heading", { name: "New purchase order", level: 1 })).toBeVisible();
  const form = page.locator("form");
  await expect(form.getByText("Deliver to")).toBeVisible();
  await expect(form.getByText("Nairobi HQ", { exact: true })).toBeVisible();
  await expect(page.getByRole("combobox", { name: "Deliver to" })).toHaveCount(0);
  await expect(page.getByText(/branches are supplied by transfer/)).toBeVisible();
});

test("a clerk receives an order into quarantine", async ({ page }) => {
  await signInAs(page, "Peter Mwangi", "/procurement/receipts");
  const expected = page.getByRole("list", { name: "Orders to receive" });
  await expected
    .getByRole("listitem")
    .filter({ hasText: "PO-00003" })
    .getByRole("link", { name: "Receive" })
    .click();
  await expect(page.getByRole("heading", { name: "Receive PO-00003", level: 1 })).toBeVisible();
  await expectNoHorizontalScroll(page);

  await page.getByLabel("Delivery note or invoice number").fill("DN-E2E-1");
  await page.getByLabel(/^Received \(/).fill("12");
  await page.getByLabel("Lot number").fill("SYN-LOT-E2E");
  await page.getByLabel("Expiry month").selectOption("09");
  await page.getByLabel("Expiry year").selectOption("2028");
  await page.getByRole("button", { name: "Review" }).click();
  await expect(page.getByRole("table", { name: "What arrived" })).toContainText("SYN-LOT-E2E");
  await page.getByRole("button", { name: "Continue" }).click();
  await page.getByRole("button", { name: "Post to quarantine" }).click();
  await expect(page.getByRole("heading", { name: "GRN-00002", level: 1 })).toBeVisible();
  await expect(page.getByText(/base units are in quarantine/)).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("a verifier releases a quarantined batch", async ({ page }) => {
  // The mock resets on each page load, so this uses the seeded posted receipt.
  await signInAs(page, "Ruth Njeri", "/procurement/quarantine");
  const receipt = page.getByRole("region", { name: "GRN-00001" });
  await receipt.getByRole("button", { name: "Release all" }).click();
  await expect(receipt).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});
