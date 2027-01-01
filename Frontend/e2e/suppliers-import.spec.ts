import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Supplier import (plan four_imports_plan, section 4), in mock mode. Every supplier here is
// made up. Seeded: SUP-SYN1 Synthetic Supplies Ltd.

const FILE = [
  "Supplier code,Supplier name,Contact person,Contact's job,Phone,Email,Days to pay,Still buying from them?",
  "SYN-20,Synthetic Twenty,A Person,Rep,0700 000 301,twenty@example.test,30,Yes",
  "SYN-21,Synthetic Supplies,,,,,,",
  ",Synthetic Late Payer,,,,,soon,",
  "",
].join("\n");

test("a supplier list is checked, a duplicate confirmed, and applied", async ({ page }) => {
  await signInAs(page, "Neema Wambui", "/procurement/suppliers");
  await page.getByRole("main").getByRole("link", { name: "Import", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Import suppliers" })).toBeVisible();
  await page
    .getByLabel("Supplier list file")
    .setInputFiles({ name: "suppliers.csv", mimeType: "text/csv", buffer: Buffer.from(FILE) });
  await page.getByRole("button", { name: "Check file" }).click();
  await expect(page).toHaveURL(/run=/);
  await expectNoHorizontalScroll(page);

  await page.getByLabel("A different supplier: create it").check();
  await page.getByRole("button", { name: "Create 2 suppliers" }).click();
  await expect(page.getByText("2 suppliers created, 1 row left out.")).toBeVisible();
  await expectNoHorizontalScroll(page);
  await page.getByRole("link", { name: "Created SYN-20" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /Synthetic Twenty/ })).toBeVisible();
});
