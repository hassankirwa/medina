import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Customer import (plan sales-customers, phase 1b), in mock mode. Every name, code and phone
// here is made up. Seeded: Coast Care Pharmacy CUS-00118 (Mombasa, phone 0712 000 412);
// route M2 is Mombasa's. New customers start at CUS-00143.

const FILE = [
  "legacy_code,name,customer_type,home_branch_code,price_level,payment_terms,kra_pin,phone,address,town,route_code,credit_limit",
  'E1,Reef Pharmacy,Pharmacy,MSA,Wholesale,30 days,,0700 000 201,Links Road,Mombasa,M2,"50,000"',
  "E2,Bad Pin Chemists,Pharmacy,MSA,Retail,Cash,P05,0700 000 202,,,,",
  "E3,Shared Line Chemists,Pharmacy,MSA,,,,0712 000 412,,,,",
  "E4,Counter Sales,Walk-in,,Retail,cash,,,,,,",
  "",
].join("\n");

const upload = (name: string) => ({ name, mimeType: "text/csv", buffer: Buffer.from(FILE) });

test("the head of branch checks a customer list, confirms a duplicate and applies it once", async ({
  page,
}) => {
  await signInAs(page, "Mary Achieng", "/customers");
  await page.getByRole("link", { name: "Import", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Import customers" })).toBeVisible();
  await expect(page.getByText("No imports yet.")).toBeVisible();

  await page.getByLabel("Customer list file").setInputFiles(upload("customers.csv"));
  await page.getByRole("button", { name: "Check file" }).click();
  await expect(page).toHaveURL(/run=/);
  const rows = page.getByRole("group", { name: "Show rows" });
  await expect(rows.getByRole("button", { name: "Ready 2" })).toBeVisible();
  await expect(rows.getByRole("button", { name: "Possible duplicates 1" })).toBeVisible();
  await expect(rows.getByRole("button", { name: "Errors 1" })).toBeVisible();
  await expectNoHorizontalScroll(page);

  const bad = page.getByRole("listitem", { name: /Row 3: Bad Pin Chemists/ });
  await expect(bad.getByText(/KRA PIN is 11 characters/)).toBeVisible();
  const reef = page.getByRole("listitem", { name: /Row 2: Reef Pharmacy/ });
  await expect(reef.getByText(/credit limit 50000.00 kept/)).toBeVisible();

  await rows.getByRole("button", { name: "Possible duplicates 1" }).click();
  const dup = page.getByRole("listitem", { name: /Row 4: Shared Line Chemists/ });
  await expect(dup.getByRole("link", { name: /CUS-00118 Coast Care Pharmacy/ })).toBeVisible();
  await expect(dup.getByText(/same phone number/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Create 2 customers" })).toBeVisible();
  await dup.getByLabel("A different customer: create it").check();
  await page.getByRole("button", { name: "Create 3 customers" }).click();

  await expect(page.getByText("3 customers created, 1 row left out.")).toBeVisible();
  await rows.getByRole("button", { name: "All 4" }).click();
  await expect(page.getByRole("link", { name: "Created CUS-00143" })).toBeVisible();
  await expect(
    page.getByRole("listitem", { name: /Row 3/ }).getByText(/Left out: has errors/),
  ).toBeVisible();

  // The same file again: its rows are already imported, so nothing is left to create.
  await page.getByLabel("Customer list file").setInputFiles(upload("customers-again.csv"));
  await page.getByRole("button", { name: "Check file" }).click();
  await expect(page.getByRole("heading", { level: 2, name: "customers-again.csv" })).toBeVisible();
  await expect(rows.getByRole("button", { name: "Already imported 3" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Create 0 customers" })).toBeDisabled();

  // History, newest first; the first run opens again from it.
  const history = page.getByRole("table");
  await expect(history.getByRole("row")).toHaveCount(3);
  await history.getByRole("link", { name: "customers.csv" }).click();
  await expect(page.getByRole("heading", { level: 2, name: "customers.csv" })).toBeVisible();
  await expect(
    page.getByRole("region", { name: "customers.csv" }).getByText("Applied", { exact: true }),
  ).toBeVisible();

  // The created customer is in the list.
  await page.getByRole("link", { name: "Customers", exact: true }).first().click();
  await page.getByLabel("Search customers").fill("Reef");
  await expect(page.getByRole("main").getByRole("link", { name: "Reef Pharmacy" })).toBeVisible();
});

test("a telesales agent keeps customers but does not import them", async ({ page }) => {
  await signInAs(page, "Amina Yusuf", "/customers/import");
  await page.getByRole("radio", { name: /Mombasa/ }).click();
  await expect(page.getByRole("heading", { name: "No access to Customer import" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Import", exact: true })).toHaveCount(0);
  await expect(page.getByRole("link", { name: "Price agreements" })).toBeVisible();
});
