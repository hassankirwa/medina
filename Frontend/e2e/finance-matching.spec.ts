import { fileURLToPath } from "node:url";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Payments → M-Pesa matching, Bank matching and Cheques (designs F7, F8; plan
// `finance` phase 6), in mock mode, with the sample statements the backend tests read
// (Backend/tests/fixtures/statements). Seeded: an earlier M-Pesa statement (QK8A1REH2Z from
// Rehema Ali's phone, suggested for Coast Care; QK8B7UNK3Y unmatched; the paybill charge set
// aside) and an earlier bank statement (a Coast Care EFT suggested by name; the Lakeview cheque
// 004512 bounced). Every name, phone, reference and amount is made up.

const fixture = (name: string) =>
  fileURLToPath(new URL(`../../Backend/tests/fixtures/statements/${name}`, import.meta.url));
const MPESA_FILE = fixture("mpesa-statement-07-dec-2026.csv");
const BANK_FILE = fixture("kcb-4417-05-07-dec-2026.csv");

const main = (page: Page) => page.getByRole("main");
const heading = (page: Page, name: string | RegExp) =>
  page.getByRole("heading", { level: 1, name });
const sections = (page: Page) => page.getByRole("navigation", { name: "Payments" });
const queue = (page: Page, name: RegExp) =>
  main(page).getByRole("group", { name: "Show lines" }).getByRole("button", { name });
const lineOf = (page: Page, reference: string) =>
  main(page).getByRole("listitem", { name: new RegExp(`^${reference},`) });

async function chooseCustomer(scope: Locator, search: string, label: RegExp) {
  await scope.getByLabel("Find the customer").fill(search);
  const select = scope.getByLabel("Customer", { exact: true });
  await expect(select.locator("option", { hasText: label })).toHaveCount(1);
  await select.selectOption({
    label: (await select.locator("option", { hasText: label }).textContent())!,
  });
}

async function openPayments(page: Page) {
  await signInAs(page, "Joyce Otieno", "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Payments", exact: true })
    .click();
}

test("finance imports an M-Pesa statement and works the queues", async ({ page }) => {
  await openPayments(page);
  await sections(page).getByRole("link", { name: "M-Pesa matching" }).click();
  await expect(heading(page, "M-Pesa matching")).toBeVisible();
  await expect(queue(page, /Suggested 1/)).toBeVisible();
  await expect(lineOf(page, "QK8A1REH2Z")).toContainText("Coast Care Pharmacy");
  await expect(lineOf(page, "QK8A1REH2Z")).toContainText("80% sure");

  await main(page).getByLabel("Statement file").setInputFiles(MPESA_FILE);
  await main(page).getByRole("button", { name: "Import" }).click();
  const done = main(page).getByRole("status");
  await expect(done).toContainText("5 lines read: 5 new, 0 already imported.");
  await expect(done).toContainText("2 matched, 1 suggested, 2 to match by hand.");
  await expect(done).toContainText("1 row not read");

  // Account numbers that are customer codes are payments already.
  await queue(page, /Matched/).click();
  await expect(lineOf(page, "QL3M8XYZ1A")).toContainText("CUS-00118 Coast Care Pharmacy");
  await expect(lineOf(page, "QL3M8XYZ1A")).toContainText("Account number is the customer's code");
  await expect(lineOf(page, "QL3M8XYZ1A")).toContainText(/RCP-2026-\d{5}/);
  await expect(lineOf(page, "QL3Q1DEF5D")).toContainText("Uhuru Clinic");

  // Rehema Ali's phone is a Coast Care contact: confirm it.
  await queue(page, /Suggested 2/).click();
  const rehema = lineOf(page, "QL3N2PQR7B");
  await expect(rehema).toContainText("Payer's phone is a customer contact");
  await rehema.getByRole("button", { name: "Confirm Coast Care Pharmacy" }).click();
  await expect(lineOf(page, "QL3N2PQR7B")).toHaveCount(0);
  await expect(queue(page, /Suggested 1/)).toBeVisible();

  // An unknown payer, matched by hand to Lakeview.
  await queue(page, /Unmatched/).click();
  await lineOf(page, "QL3P9ABC4C").getByRole("button", { name: "Match to a customer" }).click();
  const dialog = page.getByRole("dialog", { name: "Match to a customer" });
  await expect(dialog).toContainText("QL3P9ABC4C");
  await chooseCustomer(dialog, "Lake", /Lakeview Chemists/);
  await dialog.getByRole("button", { name: "Record payment" }).click();
  await expect(dialog).toBeHidden();

  // The paybill charge is set aside, with a reason.
  await lineOf(page, "QL3P9ABC4D").getByRole("button", { name: "Set aside" }).click();
  const aside = page.getByRole("dialog", { name: "Set this line aside" });
  await aside.getByRole("button", { name: "Set aside" }).click();
  await expect(aside).toContainText("Say why this is no customer's money.");
  await aside.getByLabel("Why").selectOption("Bank or M-Pesa charges");
  await aside.getByRole("button", { name: "Set aside" }).click();
  await expect(aside).toBeHidden();
  await queue(page, /Set aside/).click();
  await expect(lineOf(page, "QL3P9ABC4D")).toContainText("Set aside: Bank or M-Pesa charges");
  await queue(page, /Matched/).click();
  await expect(lineOf(page, "QL3P9ABC4C")).toContainText("Matched by hand");
  await expectNoHorizontalScroll(page);

  // The same statement again: nothing new.
  await main(page).getByLabel("Statement file").setInputFiles(MPESA_FILE);
  await main(page).getByRole("button", { name: "Import" }).click();
  await expect(done).toContainText("5 lines read: 0 new, 5 already imported.");
  await expect(main(page).getByRole("region", { name: "Statements imported" })).toContainText(
    "mpesa-statement-07-dec-2026.csv",
  );
});

test("finance imports a bank statement; a name suggestion is confirmed", async ({ page }) => {
  await openPayments(page);
  await sections(page).getByRole("link", { name: "Bank matching" }).click();
  await expect(heading(page, "Bank matching")).toBeVisible();
  await main(page).getByLabel("Statement file").setInputFiles(BANK_FILE);
  await main(page).getByRole("button", { name: "Import" }).click();
  // The returned Lakeview cheque was in the earlier statement.
  await expect(main(page).getByRole("status")).toContainText(
    "4 lines read: 3 new, 1 already imported.",
  );
  await queue(page, /Matched/).click();
  await expect(lineOf(page, "FT26344ABCDE")).toContainText("Customer code in the bank details");
  await queue(page, /Bounced/).click();
  await expect(lineOf(page, "CHQ004512")).toContainText("Lakeview Chemists");

  await queue(page, /Suggested/).click();
  const named = lineOf(page, "FT26338CCP01");
  await expect(named).toContainText("Customer's name in the bank details");
  await expect(named).toContainText("60% sure");
  await named.getByRole("button", { name: "Confirm Coast Care Pharmacy" }).click();
  await expect(lineOf(page, "FT26338CCP01")).toHaveCount(0);

  // Money out is never a customer payment.
  await queue(page, /Unmatched/).click();
  const fees = lineOf(page, "CHG120811");
  await expect(fees.getByRole("button", { name: "Match to a customer" })).toHaveCount(0);
  await expect(fees.getByRole("button", { name: "Set aside" })).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("one M-Pesa line is split across two customers (G3)", async ({ page }) => {
  await openPayments(page);
  await sections(page).getByRole("link", { name: "M-Pesa matching" }).click();
  await queue(page, /Unmatched/).click();
  await lineOf(page, "QK8B7UNK3Y").getByRole("button", { name: "Match to a customer" }).click();
  const dialog = page.getByRole("dialog", { name: "Match to a customer" });
  await dialog.getByText("Split across customers").click();
  const split = page.getByRole("dialog", { name: "Split across customers" });
  await expect(split).toContainText("left to assign KES 900.00");
  const parts = split.getByRole("list", { name: "Parts" }).getByRole("listitem");
  async function pick(n: number, search: string, label: RegExp, amount: string) {
    const row = parts.nth(n - 1);
    await row.getByLabel(`Find customer ${n}`).fill(search);
    const select = row.getByLabel(`Customer ${n}`, { exact: true });
    await expect(select.locator("option", { hasText: label })).toHaveCount(1);
    await select.selectOption({
      label: (await select.locator("option", { hasText: label }).textContent())!,
    });
    await row.getByLabel(`Amount ${n} (KES)`).fill(amount);
  }
  await pick(1, "Lake", /Lakeview Chemists/, "500");
  await pick(2, "Coast", /Coast Care Pharmacy/, "300");
  await split.getByRole("button", { name: "Record payments" }).click();
  await expect(split.getByRole("alert")).toContainText("KES 100.00 is still to assign.");
  await parts.nth(1).getByLabel("Amount 2 (KES)").fill("400");
  await expect(split).toContainText("left to assign KES 0.00");
  await split.getByRole("button", { name: "Record payments" }).click();
  await expect(split).toBeHidden();

  await queue(page, /Matched/).click();
  const done = main(page).getByRole("list", { name: "Split of QK8B7UNK3Y" });
  await expect(done).toContainText("Lakeview Chemists KES 500.00");
  await expect(done).toContainText("Coast Care Pharmacy KES 400.00");
  await expect(done.getByRole("link", { name: /RCP-2026-\d{5}/ })).toHaveCount(2);
  await expectNoHorizontalScroll(page);
});

test("a cheque is banked and cleared; a returned one bounces its payment", async ({ page }) => {
  await openPayments(page);
  // Two cheques from Coast Care.
  for (const [number, amount] of [
    ["004600", "2000"],
    ["004601", "1500"],
  ] as const) {
    await sections(page).getByRole("link", { name: "Record payment" }).click();
    await chooseCustomer(main(page), "Coast", /Coast Care Pharmacy/);
    await main(page).getByText("Cheque", { exact: true }).click();
    await main(page).getByLabel("Amount (KES)").fill(amount);
    await main(page).getByLabel("Cheque no.").fill(number);
    await main(page).getByLabel("Bank", { exact: true }).fill("Equity");
    await main(page).getByRole("button", { name: "Save payment" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Close" }).click();
  }

  await sections(page).getByRole("link", { name: "Cheques" }).click();
  await expect(heading(page, "Cheques")).toBeVisible();
  const first = main(page).getByRole("listitem", { name: /Cheque 004600/ });
  await expect(first).toContainText("Received");
  await first.getByRole("button", { name: "Mark banked" }).click();
  await page
    .getByRole("dialog", { name: "Cheque 004600 banked" })
    .getByRole("button", { name: "Save" })
    .click();
  await expect(first).toContainText("Banked");
  await first.getByRole("button", { name: "Mark cleared" }).click();
  await page
    .getByRole("dialog", { name: "Cheque 004600 cleared" })
    .getByRole("button", { name: "Save" })
    .click();
  // Cleared cheques leave the open list.
  await expect(first).toHaveCount(0);
  await main(page).getByRole("button", { name: "All cheques" }).click();
  await expect(first).toContainText("Cleared");
  await expect(main(page).getByRole("listitem", { name: /Cheque 004512/ })).toContainText(
    "Bounced",
  );

  // The bank returns 004601: the bounce is suggested and confirmed.
  await sections(page).getByRole("link", { name: "Bank matching" }).click();
  await main(page)
    .getByLabel("Statement file")
    .setInputFiles({
      name: "kcb-returned.csv",
      mimeType: "text/csv",
      buffer: Buffer.from(
        "Transaction Date,Value Date,Transaction Details,Reference,Money Out,Money In\r\n" +
          "08/12/2026,08/12/2026,CHQ 004601 RETURNED UNPAID,CHQ004601,1500.00,\r\n",
      ),
    });
  await main(page).getByRole("button", { name: "Import" }).click();
  await expect(main(page).getByRole("status")).toContainText("1 line read: 1 new");
  const returned = lineOf(page, "CHQ004601");
  await expect(returned).toContainText("Returns a cheque the customer paid with");
  await returned.getByRole("button", { name: "Confirm bounce" }).click();
  const bounce = page.getByRole("dialog", { name: "Confirm the bounce" });
  await expect(bounce).toContainText("Coast Care Pharmacy");
  await bounce.getByRole("button", { name: "Reverse the cheque payment" }).click();
  await expect(bounce).toBeHidden();
  await queue(page, /Bounced 2/).click();
  await expect(lineOf(page, "CHQ004601")).toBeVisible();

  await sections(page).getByRole("link", { name: "Cheques" }).click();
  await main(page).getByRole("button", { name: "All cheques" }).click();
  await expect(main(page).getByRole("listitem", { name: /Cheque 004601/ })).toContainText(
    "Bounced",
  );
  await expectNoHorizontalScroll(page);
});

test("the auditor reads the queues and the register but changes nothing", async ({ page }) => {
  await signInAs(page, "Peter Kamau", "/finance/matching/mpesa");
  await expect(heading(page, "M-Pesa matching")).toBeVisible();
  await expect(main(page).getByLabel("Statement file")).toHaveCount(0);
  await expect(lineOf(page, "QK8A1REH2Z")).toBeVisible();
  await expect(main(page).getByRole("button", { name: /Confirm/ })).toHaveCount(0);
  await expect(main(page).getByRole("button", { name: "Set aside", exact: true })).toHaveCount(0);
  await sections(page).getByRole("link", { name: "Cheques" }).click();
  await main(page).getByRole("button", { name: "All cheques" }).click();
  await expect(main(page).getByRole("listitem", { name: /Cheque 004512/ })).toBeVisible();
  await expect(main(page).getByRole("button", { name: /Mark/ })).toHaveCount(0);
});
