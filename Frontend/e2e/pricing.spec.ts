import { readFile } from "node:fs/promises";
import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

test("finance requests a price change from the product page", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/products?q=para");
  await page
    .getByRole("table", { name: "Products" })
    .getByRole("link", { name: /Paracetamol/ })
    .click();
  await page.getByRole("link", { name: /Change price/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Price change request" })).toBeVisible();
  await expect(page.getByText("Average cost per tablet")).toBeVisible();

  const box = page.getByRole("list", { name: "Prices" }).getByRole("listitem").first();
  await page.getByLabel(/Wholesale · per box/).fill("335.5");
  await expect(box).toContainText("Rounds to 336.00");
  await expect(box).toContainText("+5.0%");
  await expect(box).toContainText("22.5% → 26.2%");
  await page.getByLabel("Reason").fill("Supplier cost increase on the latest receipt");
  await expectNoHorizontalScroll(page);
  await page.getByRole("button", { name: "Submit for approval" }).click();

  // PCR-00009 and 00010 are Mombasa's own seeded prices.
  await expect(page.locator(".chip", { hasText: "PCR-00011" })).toBeVisible();
  await expect(page.locator(".chip", { hasText: "Awaiting approval" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Approve price change" })).toBeDisabled();
  await expect(page.getByText(/You drafted, edited or submitted this price change/)).toBeVisible();
  await expect(page.getByRole("region", { name: "Who is affected" })).toContainText(
    "Arrives with Customers / Sales",
  );
  await expectNoHorizontalScroll(page);
});

test("the director approves a pending price change from the price lists", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/products/price-lists");
  await expect(page.getByRole("heading", { level: 1, name: "Price lists" })).toBeVisible();
  await expect(page.getByRole("list", { name: "Prices by branch" })).toContainText("320.00");
  await expectNoHorizontalScroll(page);

  await page
    .getByRole("list", { name: "Price change requests" })
    .getByRole("link", { name: /PCR-00004/ })
    .click();
  await expect(page.getByRole("heading", { level: 1, name: "Price change request" })).toBeVisible();
  await expect(page.getByRole("list", { name: "Price history" })).toContainText("320.00");
  await expectNoHorizontalScroll(page);
  await page.getByLabel("Approver comment").fill("Matches the new supplier terms");
  await page.getByRole("button", { name: "Approve price change" }).click();
  await expect(page.locator(".chip", { hasText: "Approved · scheduled" })).toBeVisible();
  await expect(page.getByRole("list", { name: "Approval timeline" })).toContainText(
    "Matches the new supplier terms",
  );
});

test("finance sets a branch price from the price lists by branch", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/products/price-lists");
  const list = page.getByRole("list", { name: "Prices by branch" });
  const msa = list
    .getByRole("listitem")
    .filter({ hasText: "Paracetamol" })
    .filter({ hasText: "Mombasa branch (MSA)" });
  // Mombasa's own price, checked on its branch cost (248.00 + 2% transfer).
  await expect(msa).toContainText("290.00");
  await expect(msa).toContainText("252.96");
  await expect(msa).toContainText("278.26");
  await page.getByRole("link", { name: /Branch prices only/ }).click();
  await expect(page).toHaveURL(/own=true/);
  await expectNoHorizontalScroll(page);

  await page.getByRole("link", { name: "Kisumu branch" }).click();
  await expect(
    page.getByText("Kisumu branch uses the organization price list for every product"),
  ).toBeVisible();
  await page.getByRole("link", { name: /Branch prices only/ }).click();
  await list
    .getByRole("listitem")
    .filter({ hasText: "Paracetamol" })
    .first()
    .getByRole("link", { name: "Set branch price" })
    .click();
  await expect(page.getByText(/SKU-000101 · Kisumu branch only/)).toBeVisible();
  const box = page.getByRole("list", { name: "Prices" }).getByRole("listitem").first();
  await expect(box).toContainText("branch cost 252.96 · minimum 278.26");
  await page.getByLabel(/Wholesale · per box/).fill("300");
  await page.getByLabel("Reason").fill("Kisumu competitor pricing");
  await page.getByRole("button", { name: "Submit for approval" }).click();
  await expect(page.locator(".chip", { hasText: "Awaiting approval" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Who is affected" })).toContainText(
    "Other branches and the main warehouse",
  );
  await expectNoHorizontalScroll(page);
});

test("finance proposes pricing settings; approval waits for someone else", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/products/price-lists/settings");
  await expect(page.getByRole("heading", { level: 1, name: "Pricing settings" })).toBeVisible();
  await expect(page.getByRole("region", { name: "In force" })).toContainText("10%");
  const form = page.getByRole("region", { name: "Propose a change" });
  await form.getByLabel(/Flag a gross margin under/).fill("18");
  await form.getByLabel("Comment").fill("Flag thinner margins earlier");
  await expectNoHorizontalScroll(page);
  await form.getByRole("button", { name: "Submit for approval" }).click();
  const pending = page.getByRole("region", { name: /Proposed change/ });
  await expect(pending).toContainText("Awaiting approval");
  await expect(pending.getByRole("button", { name: "Approve settings" })).toBeDisabled();
  await expectNoHorizontalScroll(page);
});

test("finance exports Mombasa prices, edits one and imports it back as a draft", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/products/price-lists");
  await page.getByRole("link", { name: /Import & export/ }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: "Import & export price lists" }),
  ).toBeVisible();

  // Export Mombasa's list as CSV (mock mode writes CSV only).
  await page.getByLabel("List", { exact: true }).selectOption({ label: "Mombasa branch (MSA)" });
  await page.getByLabel("CSV (UTF-8)").check();
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.getByRole("button", { name: "Export Mombasa branch prices" }).click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/^prices-MSA-\d{4}-\d{2}-\d{2}\.csv$/);
  const exported = (await readFile((await download.path())!, "utf8")).replace(/^\uFEFF/, "");
  const lines = exported.trim().split("\r\n");
  expect(lines[0]).toMatch(/^product_code,branch_code,price_level,new_price,effective_date,/);
  expect(lines[0]).toContain(",cost,minimum_price,");

  // A new wholesale box price for paracetamol; every other row stays blank (no change).
  const edited = lines
    .map((l) =>
      l.startsWith("SKU-000101,MSA,WHOLESALE_BOX,")
        ? l.replace("SKU-000101,MSA,WHOLESALE_BOX,,", "SKU-000101,MSA,WHOLESALE_BOX,300.00,")
        : l,
    )
    .join("\r\n");
  expect(edited).not.toEqual(exported.trim());

  await page.getByRole("button", { name: "Next: upload a file" }).click();
  await page.getByLabel("Excel or CSV file").setInputFiles({
    name: "mombasa-prices.csv",
    mimeType: "text/csv",
    buffer: Buffer.from(edited, "utf8"),
  });
  await page.getByRole("button", { name: "Read file" }).click();
  await expect(page.getByText("Read OK")).toBeVisible();
  await page.getByRole("button", { name: "Check rows", exact: true }).click();

  const results = page.getByRole("list", { name: "Row results" });
  await expect(results.getByRole("button", { name: /Ready/ })).toContainText("1");
  await expect(results.getByRole("button", { name: /Error/ })).toContainText("0");
  await expectNoHorizontalScroll(page);
  await page.getByLabel("Reason").fill("December Mombasa price review");
  await page.getByRole("button", { name: /Create price change request · 1 line/ }).click();

  await expect(
    page.getByRole("heading", { name: "Draft PCR-00011 created with 1 line" }),
  ).toBeVisible();
  await page.getByRole("link", { name: "Open PCR-00011" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Price change request" })).toBeVisible();
  await expect(page.getByText(/1 products? · imported/)).toBeVisible();
});
