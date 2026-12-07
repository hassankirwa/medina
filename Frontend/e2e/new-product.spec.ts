import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

async function pick(page: Page, label: string, typed: string, option: RegExp) {
  await page.getByRole("combobox", { name: label }).fill(typed);
  await page.getByRole("option", { name: option }).click();
}

test("procurement drafts a combination medicine on one page and submits it for review", async ({
  page,
}) => {
  await signInAs(page, "Brian Kiptoo", "/products/catalogue");
  await page.getByRole("link", { name: "New product" }).click();
  await expect(page).toHaveURL(/\/products\/new$/);
  await expect(page.getByRole("heading", { name: "New product", level: 1 })).toBeVisible();
  await expect(page.getByText("Draft · not visible to sales")).toBeVisible();

  // 1 Basics: two ingredients with strengths per 5 ml, and the live label line.
  await page.getByLabel("Dosage form").selectOption("suspension");
  await pick(page, "Ingredient 1", "amox", /Amoxicillin \(synthetic\)/);
  await page.getByLabel("Amount", { exact: true }).first().fill("200");
  await page.getByRole("button", { name: "Add ingredient" }).click();
  await pick(page, "Ingredient 2", "para", /Paracetamol \(synthetic\)/);
  await page.getByLabel("Amount", { exact: true }).nth(1).fill("28");
  await page.getByLabel("Strength per unit").selectOption("ml");
  await page.getByLabel("Strength per amount").fill("5");
  await expect(page.getByText(/Label reads:/)).toContainText(
    "Amoxicillin (synthetic) 200 mg + Paracetamol (synthetic) 28 mg per 5 ml",
  );

  // 2 Classification: schedule, a new category, PPB number.
  await page.getByRole("radio", { name: /Prescription \(Rx\)/ }).click();
  await page.getByRole("button", { name: "New category" }).click();
  await page.getByLabel("Category name").fill("Combination antibiotics");
  await page.getByRole("button", { name: "Add category" }).click();
  await expect(page.getByLabel("Category", { exact: true })).toHaveValue(/.+/);
  await page.getByLabel("PPB registration no.").fill("SYN-PPB-7788");

  // 3 Units; 4 Pricing comes after approval; 5 no rule rights for procurement.
  await page.getByLabel("Base unit", { exact: true }).fill("bottle");
  await page.getByLabel("Presentation").fill("bottle");
  await expect(page.getByText("Prices come after approval")).toBeVisible();
  await expect(page.getByText(/Reorder levels are set by a branch manager/)).toBeVisible();

  const checklist = page.getByRole("list", { name: "Checklist" });
  await expect(checklist).toContainText("2 ingredients with strengths");
  await expect(checklist).toContainText("Category: Combination antibiotics");
  await expectNoHorizontalScroll(page);

  await page.getByRole("button", { name: "Save as draft" }).click();
  await expect(page).toHaveURL(/\/products\/p\/[^/]+\/edit\?saved=true/);
  await expect(page.getByRole("status").filter({ hasText: "Saved as a draft" })).toBeVisible();
  await expect(page.getByText(/^SKU-\d+$/)).toBeVisible();
  await expect(page.getByLabel("PPB registration no.")).toHaveValue("SYN-PPB-7788");

  await page.getByRole("button", { name: "Submit for review" }).click();
  await expect(page).toHaveURL(/\/products\/p\/[^/]+$/);
  await expect(page.getByText("In review").first()).toBeVisible();
});

test("a super administrator sets reorder levels per branch with the product", async ({ page }) => {
  await signInAs(page, "Neema Wambui", "/products/new");
  await page.getByLabel("Kind").selectOption("other");
  await page.getByLabel("Product name").fill("Synthetic cotton wool 400 g");
  await page.getByLabel("Base unit", { exact: true }).fill("piece");
  await page.getByLabel("Presentation").fill("roll");

  const rules = page.getByRole("table", { name: "Reorder level and maximum stock by branch" });
  await rules.getByLabel("Nairobi HQ reorder at").fill("40");
  await rules.getByLabel("Nairobi HQ max").fill("10");
  await page.getByRole("button", { name: "Save as draft" }).click();
  await expect(rules.getByText("Must be above the reorder level.")).toBeVisible();

  await rules.getByLabel("Nairobi HQ max").fill("400");
  await page.getByRole("button", { name: "Save as draft" }).click();
  await expect(page).toHaveURL(/\/edit\?saved=true/);
  await expect(rules.getByLabel("Nairobi HQ reorder at")).toHaveValue("40");
  await expect(rules.getByLabel("Nairobi HQ max")).toHaveValue("400");
  await expect(rules.getByLabel("Mombasa branch reorder at")).toHaveValue("");
});

test("an approved product keeps its identity; profile and rules still change", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await signInAs(page, "Neema Wambui", "/products/new");
  await expect(page.getByRole("heading", { name: "New product", level: 1 })).toBeVisible();
  await expectNoHorizontalScroll(page);

  // The mock catalogue's seeded, approved product.
  await page.goto("/products/p/10000000-0000-4000-8000-000000000005/edit");
  await expect(page.getByText(/Approved name and composition are never rewritten/)).toBeVisible();
  await expect(page.getByLabel("Category", { exact: true })).toHaveValue(/.+/);
  const rules = page.getByRole("table", { name: "Reorder level and maximum stock by branch" });
  await expect(rules.getByLabel("Nairobi HQ reorder at")).toHaveValue("300");
  await expectNoHorizontalScroll(page);

  await rules.getByLabel("Nairobi HQ reorder at").fill("250");
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Saved." })).toBeVisible();
});

test("readers without drafting rights are told so", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/products/new");
  await expect(page.getByRole("heading", { name: "No access to product drafting" })).toBeVisible();
});
