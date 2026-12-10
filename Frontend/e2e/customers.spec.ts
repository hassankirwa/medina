import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Customers (sales designs S1–S3), in mock mode. Seeded: Cash walk-in, Uhuru Clinic (HQ),
// Coast Care Pharmacy CUS-00118 (Mombasa, orders phone 0712 000 412), Lakeview Chemists
// (Kisumu, on hold), Jamii Dispensary (Kisumu, blocked). New customers start at CUS-00143.

const customerLink = (page: Page, name: string) =>
  page.getByRole("main").getByRole("link", { name, exact: true });

test("lists every customer, filters by status in the URL and finds one by phone", async ({
  page,
}) => {
  await signInAs(page, "Mary Achieng", "/customers");
  await expect(page.getByRole("heading", { level: 1, name: "Customers" })).toBeVisible();
  for (const name of ["Coast Care Pharmacy", "Lakeview Chemists", "Uhuru Clinic"])
    await expect(customerLink(page, name)).toBeVisible();
  await expectNoHorizontalScroll(page);

  await page.getByLabel("Status").selectOption("on_hold");
  await expect(page).toHaveURL(/status=on_hold/);
  await expect(customerLink(page, "Lakeview Chemists")).toBeVisible();
  await expect(customerLink(page, "Coast Care Pharmacy")).toHaveCount(0);

  await page.getByLabel("Status").selectOption("");
  await page.getByLabel("Search customers").fill("0712 000 412");
  await expect(page).toHaveURL(/q=0712/);
  await expect(customerLink(page, "Coast Care Pharmacy")).toBeVisible();
  await expect(customerLink(page, "Uhuru Clinic")).toHaveCount(0);
});

test("a telesales agent adds a customer, sees the possible duplicate and confirms", async ({
  page,
}) => {
  await signInAs(page, "Amina Yusuf", "/customers/new");
  await page.getByRole("radio", { name: /Mombasa/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "New customer" })).toBeVisible();

  await page.getByLabel("Customer name").fill("Coast Care Chemists");
  await page.getByLabel("Home branch").selectOption({ label: "Mombasa branch" });
  await page.getByLabel("KRA PIN (optional)").fill("P05123");
  await page.getByLabel("Contact 1 name").fill("Amina Hassan");
  await page.getByLabel("Contact 1 phone").fill("0712 000 412");
  await page.getByLabel("Address 1 name").fill("Shop");
  await page.getByLabel("Address 1 street").fill("Nyali Centre");
  await page.getByRole("button", { name: "Save customer" }).click();
  // Checked before sending: the KRA PIN shape and the payment terms.
  await expect(page.getByText(/fields need fixing/)).toBeVisible();
  await expect(
    page.getByText("KRA PIN is 11 characters: a letter, 9 digits, a letter."),
  ).toBeVisible();

  await page.getByLabel("KRA PIN (optional)").fill("P051234999Z");
  await page.getByLabel("Payment terms").selectOption({ label: "30-day terms" });
  await page.getByRole("button", { name: "Save customer" }).click();
  const banner = page.getByRole("alert", { name: "Possible duplicate" });
  await expect(banner).toContainText("Coast Care Pharmacy (CUS-00118)");
  await expect(banner).toContainText("same phone number");
  await expect(banner.getByRole("link", { name: "Open CUS-00118" })).toBeVisible();
  await expectNoHorizontalScroll(page);

  await banner.getByRole("button", { name: "It is a different customer" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Coast Care Chemists" })).toBeVisible();
  await expect(page.getByText(/CUS-00143 · Pharmacy · Home branch Mombasa/)).toBeVisible();
  await page.getByRole("link", { name: "History" }).click();
  await expect(page.getByRole("list", { name: "Customer history" })).toContainText(
    "Customer created",
  );
});

test("a stale edit asks to reload, and a hold needs a reason", async ({ page }) => {
  await signInAs(page, "Mary Achieng", "/customers");
  await customerLink(page, "Coast Care Pharmacy").click();
  await expect(page.getByRole("heading", { level: 1, name: "Coast Care Pharmacy" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Contacts" })).toContainText("Salim Omar");

  await page.getByRole("link", { name: "Edit", exact: true }).click();
  await page.getByLabel("Notes (optional)").fill("Changed by me");
  // Someone else saves the customer meanwhile.
  await page.evaluate(() =>
    (
      window as unknown as { __medinaMock?: { touchCustomer: (c: string) => void } }
    ).__medinaMock?.touchCustomer("CUS-00118"),
  );
  await page.getByRole("button", { name: "Save customer" }).click();
  await expect(
    page.getByText("Someone changed this customer. Reload to see their changes."),
  ).toBeVisible();
  await page.getByRole("button", { name: "Reload" }).click();
  await expect(page.getByLabel("Notes (optional)")).toHaveValue(/Prefers deliveries before 11:00/);
  await page.getByRole("link", { name: "Cancel" }).click();

  await page.getByRole("button", { name: "Put on hold" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Put on hold" }).click();
  await expect(dialog.getByText("Give a reason.")).toBeVisible();
  await dialog.getByLabel("Reason (required)").fill("Overdue 12,400.00 not cleared by Friday");
  await dialog.getByRole("button", { name: "Put on hold" }).click();
  await expect(page.getByText("On hold: Overdue 12,400.00 not cleared by Friday")).toBeVisible();
  await expect(page.getByRole("button", { name: "Release hold" })).toBeVisible();
  await page.getByRole("link", { name: "History" }).click();
  await expect(page.getByRole("list", { name: "Customer history" })).toContainText("Put on hold");
});

test("the director reads and unblocks but does not edit", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/customers");
  await expect(page.getByRole("heading", { level: 1, name: "Customers" })).toBeVisible();
  await expect(page.getByRole("link", { name: "New customer" })).toHaveCount(0);
  await customerLink(page, "Jamii Dispensary").click();
  await expect(page.getByRole("heading", { level: 1, name: "Jamii Dispensary" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Unblock" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Edit", exact: true })).toHaveCount(0);
  // The director writes no orders, and a blocked customer takes none.
  await expect(page.getByRole("link", { name: "New order" })).toHaveCount(0);
  await page.getByRole("link", { name: "Credit", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Ageing of the balance" })).toBeVisible();
});

test("the warehouse has no customer access", async ({ page }) => {
  await signInAs(page, "Peter Mwangi", "/customers");
  await expect(page.getByRole("heading", { name: "No access to Customers" })).toBeVisible();
});

test("on a phone the list and the customer read as cards", async ({ page }, testInfo) => {
  test.skip(testInfo.project.name !== "phone", "phone layout only");
  await signInAs(page, "Mary Achieng", "/customers");
  const list = page.getByRole("list", { name: "Customers by name" });
  await expect(list).toBeVisible();
  await expect(list.getByRole("link", { name: /0712 000 412/ })).toBeVisible();
  await customerLink(page, "Coast Care Pharmacy").click();
  await expect(page.getByRole("heading", { level: 1, name: "Coast Care Pharmacy" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Contacts" }).getByRole("table")).toHaveCount(0);
  await expect(page.getByRole("link", { name: "0712 000 018" })).toBeVisible();
  await expectNoHorizontalScroll(page);
});
