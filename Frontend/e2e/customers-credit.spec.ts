import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Customer credit (sales designs S1, S2e, S4a, S4b, CR1, CR2 reduced), in mock mode. Seeded:
// Coast Care CUS-00118 100,000.00 limit, request CLR-00005 to 130,000.00 by Joyce Otieno
// (finance) waiting; Lakeview CUS-00131 50,000.00, on hold; Uhuru CUS-00087 40,000.00. Those
// three are on the finance ledger, which gives their balance (plan `finance` 5.4), so recorded
// balances no longer apply to them. Jamii CUS-00142, blocked, keeps a recorded balance:
// 18,900.00 against 15,000.00. Every sign-in reloads the
// page and so the mock data: each test signs in once.

const main = (page: Page) => page.getByRole("main");
const customerLink = (page: Page, name: string) =>
  main(page).getByRole("link", { name, exact: true });

test("finance asks for a new limit and cannot approve it themselves", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/customers");
  await customerLink(page, "Uhuru Clinic").click();
  await expect(page.getByRole("heading", { level: 1, name: "Uhuru Clinic" })).toBeVisible();
  await expect(
    page.getByRole("definition").filter({ hasText: "KES 40,000.00" }).first(),
  ).toBeVisible();
  await page.getByRole("link", { name: "Credit", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Ageing of the balance" })).toBeVisible();
  // On the ledger: the credit profile (F10b) shows for finance.
  await expect(page.getByRole("heading", { name: "Payment behaviour" })).toBeVisible();
  await expect(page.getByText(/Not enough history/)).toBeVisible();

  await page.getByRole("button", { name: "Request new limit" }).click();
  const dialog = page.getByRole("dialog", { name: "Request new credit limit" });
  await dialog.getByRole("button", { name: "Send for approval" }).click();
  await expect(dialog.getByText("Enter the new limit.")).toBeVisible();
  await expect(dialog.getByText("Give a reason.")).toBeVisible();
  await dialog.getByLabel("New limit (KES)").fill("60,000");
  await expect(dialog.getByText("+20,000.00 (+50%)")).toBeVisible();
  await dialog.getByLabel("Reason (required)").fill("Second clinic opened; pays on time");
  await dialog.getByRole("button", { name: "Send for approval" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText(/Pending request CLR-00006/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Request new limit" })).toHaveCount(0);

  await page.getByRole("link", { name: "Open approval" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /Uhuru Clinic/ })).toBeVisible();
  await expect(
    main(page).getByText("You created this. Another approver must decide."),
  ).toBeVisible();
  await expect(page.getByRole("button", { name: "Approve" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Reject" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Withdraw" })).toBeEnabled();
  await expectNoHorizontalScroll(page);
});

test("the director approves a waiting limit and the customer's limit changes", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/customers/credit/requests");
  await expect(page.getByRole("heading", { level: 1, name: "Limit requests" })).toBeVisible();
  await main(page).getByRole("link", { name: "CLR-00005" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /Coast Care Pharmacy/ })).toBeVisible();
  await page.getByLabel("Comment").fill("Approved for the coast season");
  await page.getByRole("button", { name: "Approve" }).click();
  await expect(main(page).getByText("Approved", { exact: true }).first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Approve" })).toHaveCount(0);

  await page.getByRole("link", { name: "Credit control", exact: true }).first().click();
  const row = main(page).getByRole("row", { name: /Coast Care Pharmacy/ });
  await expect(row).toContainText("130,000.00");
});

test("rejecting a limit request needs a comment", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/customers/credit/requests");
  await main(page).getByRole("link", { name: "CLR-00005" }).click();
  await page.getByRole("button", { name: "Reject" }).click();
  await expect(page.getByText("Give a reason for rejecting.")).toBeVisible();
  await page.getByLabel("Comment").fill("Clear the 31–60 balance first");
  await page.getByRole("button", { name: "Reject" }).click();
  await expect(main(page).getByText("Rejected", { exact: true }).first()).toBeVisible();
  await expect(page.getByText("Clear the 31–60 balance first").first()).toBeVisible();
});

test("telesales sees the credit summary but no credit control and no age bands", async ({
  page,
}) => {
  await signInAs(page, "Amina Yusuf", "/customers");
  await page.getByRole("radio", { name: /Mombasa/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Customers" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Credit control" })).toHaveCount(0);
  await customerLink(page, "Coast Care Pharmacy").click();
  const strip = page.getByRole("definition").filter({ hasText: "KES 100,000.00" });
  await expect(strip.first()).toBeVisible();
  await page.getByRole("link", { name: "Credit", exact: true }).click();
  await expect(page.getByText(/Pending request CLR-00005/)).toBeVisible();
  await expect(page.getByText("Age bands and the balance and limit history are for")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Ageing of the balance" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Request new limit" })).toHaveCount(0);
  await expect(page.getByRole("link", { name: "Open approval" })).toHaveCount(0);
});

const FILE = [
  "customer_code,balance,not_due,days_1_30,days_31_60,days_61_90,days_90_plus,as_of",
  "CUS-00142,9500.00,9500.00,0,0,0,0,2026-12-05",
  "CUS-00001,950.00,950.00,0,0,0,0,2026-12-05",
  "CUS-00118,95000.00,80000.00,15000.00,0,0,0,2026-12-05",
  "CUS-99999,10.00,10.00,0,0,0,0,2026-12-05",
].join("\n");
const upload = (name: string) => ({ name, mimeType: "text/csv", buffer: Buffer.from(FILE) });

test("finance uploads balances, records them once and the same file is refused", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/customers/credit/uploads");
  await expect(page.getByRole("heading", { name: "Upload balances" })).toBeVisible();
  await page.getByLabel("Balance file").setInputFiles(upload("balances-dec.csv"));
  await page.getByRole("button", { name: "Check file" }).click();
  await expect(page).toHaveURL(/run=/);
  const rows = page.getByRole("group", { name: "Show rows" });
  await expect(rows.getByRole("button", { name: "Ready 2" })).toBeVisible();
  await rows.getByRole("button", { name: "Errors 2" }).click();
  await expect(main(page).getByText(/no customer CUS-99999/)).toBeVisible();
  // Coast Care is on the ledger: its balance comes from posted entries.
  await expect(main(page).getByText(/CUS-00118 is on the ledger/)).toBeVisible();
  await page.getByRole("button", { name: "Record 2 balances" }).click();
  await expect(page.getByRole("status").filter({ hasText: "2 balances recorded." })).toBeVisible();

  await page.getByLabel("Balance file").setInputFiles(upload("balances-dec-again.csv"));
  await page.getByRole("button", { name: "Check file" }).click();
  await expect(
    page.getByRole("heading", { level: 2, name: "balances-dec-again.csv" }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Record 2 balances" }).click();
  await expect(
    page.getByText("This file was already applied. Nothing was recorded twice."),
  ).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("the list shows used of limit and filters to customers over their limit", async ({ page }) => {
  await signInAs(page, "Mary Achieng", "/customers");
  await expect(customerLink(page, "Coast Care Pharmacy")).toBeVisible();
  await page.getByLabel("Over limit").check();
  await expect(page).toHaveURL(/over=true/);
  await expect(customerLink(page, "Jamii Dispensary")).toBeVisible();
  await expect(
    main(page)
      .getByText(/Over limit by KES 3,900.00/)
      .first(),
  ).toBeVisible();
  await expect(customerLink(page, "Coast Care Pharmacy")).toHaveCount(0);
  await expect(customerLink(page, "Uhuru Clinic")).toHaveCount(0);
  await expect(customerLink(page, "Lakeview Chemists")).toHaveCount(0);
});

test("on a phone the credit summary and credit control read without sideways scroll", async ({
  page,
}, testInfo) => {
  test.skip(testInfo.project.name !== "phone", "phone layout only");
  await signInAs(page, "Grace Wanjiku", "/customers?over=true");
  await customerLink(page, "Jamii Dispensary").click();
  await expect(page.getByRole("heading", { level: 1, name: "Jamii Dispensary" })).toBeVisible();
  await expect(page.getByText(/Over the limit by/)).toBeVisible();
  await expectNoHorizontalScroll(page);
  await page.getByRole("link", { name: "Credit", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Ageing of the balance" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Limit history" })).toBeVisible();
  await expectNoHorizontalScroll(page);
});
