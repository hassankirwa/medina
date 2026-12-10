import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Statements, receivables ageing and the customer's Account tab (designs F9, F9p,
// F9a, F10; plan `finance` phase 5.4), in mock mode. All from the seeded ledger, all made up:
// Coast Care Pharmacy (CUS-00118) owes INV-0197 11,400.00, INV-0205 26,000.00 and INV-0231
// 2,900.60 (40,300.60); RCP-2026-00001 paid its INV-0168. Uhuru Clinic (CUS-00087) owes INV-0236
// 11,600.00 with RCP-2026-00002 3,500.00 on account (8,100.00). Lakeview's cheque bounced, so
// INV-0160 9,500.00 is owed again. Ages depend on today's date, so only amounts that don't are
// checked here; the bands themselves are proven against the API (Backend `receivables.rs`).

const COAST = "c2000000-0000-4000-8000-000000000118";
const UHURU = "c2000000-0000-4000-8000-000000000087";

const main = (page: Page) => page.getByRole("main");
const heading = (page: Page, name: string | RegExp) =>
  page.getByRole("heading", { level: 1, name });
const financeNav = (page: Page) => page.getByRole("navigation", { name: "Finance sections" });

async function chooseCustomer(page: Page, search: string, label: RegExp) {
  await main(page).getByLabel("Find the customer").fill(search);
  const select = main(page).getByLabel("Customer", { exact: true });
  await expect(select.locator("option", { hasText: label })).toHaveCount(1);
  await select.selectOption({
    label: (await select.locator("option", { hasText: label }).textContent())!,
  });
}

test("finance reads a customer's statement with a running balance and prints it", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await financeNav(page).getByRole("link", { name: "Statements" }).click();
  await expect(heading(page, "Customer statement")).toBeVisible();
  await expect(main(page)).toContainText("Choose a customer");
  await chooseCustomer(page, "Coast", /Coast Care Pharmacy/);
  await main(page).getByLabel("From").fill("2026-01-01");

  await expect(heading(page, "Statement · Coast Care Pharmacy")).toBeVisible();
  await expect(main(page)).toContainText("Closing");
  await expect(main(page)).toContainText("KES 40,300.60");
  if ((page.viewportSize()?.width ?? 0) >= 640) {
    const activity = main(page).getByRole("table", { name: "Account activity" });
    await expect(activity.getByRole("row", { name: /Opening balance/ })).toContainText("0.00");
    await expect(activity.getByRole("row", { name: /RCP-2026-00001/ })).toContainText(
      "M-Pesa QK7X2ABC9D",
    );
    await expect(activity.getByRole("row", { name: /INV-0197/ })).toBeVisible();
  } else {
    const activity = main(page).getByRole("list", { name: "Account activity" });
    await expect(activity).toContainText("Payment RCP-2026-00001");
  }
  await expect(main(page)).toContainText("Ageing at");
  await expectNoHorizontalScroll(page);

  await main(page).getByRole("link", { name: "PDF" }).click();
  const printed = page.getByRole("article", { name: "Statement" });
  await expect(printed).toContainText("Statement of account");
  await expect(printed).toContainText("Closing balance KES 40,300.60");
  await expect(page.getByRole("button", { name: "Print or save as PDF" })).toBeVisible();
  await page.getByRole("link", { name: "Back to the statement" }).click();
  await expect(heading(page, "Statement · Coast Care Pharmacy")).toBeVisible();
});

test("receivables ageing comes from the ledger and opens the invoices behind an amount", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await financeNav(page).getByRole("link", { name: "Credit control" }).click();
  await expect(heading(page, "Receivables ageing")).toBeVisible();
  const table = main(page).getByRole("table", { name: "Receivables by age" });
  const coast = table.getByRole("row", { name: /Coast Care Pharmacy/ });
  await expect(coast).toContainText("40,300.60");
  await expect(coast).toContainText("100,000.00");
  const uhuru = table.getByRole("row", { name: /Uhuru Clinic/ });
  await expect(uhuru).toContainText("−3,500.00");
  await expect(uhuru).toContainText("8,100.00");
  await expect(table.getByRole("row", { name: /Lakeview Chemists/ })).toContainText("9,500.00");
  await expect(table.getByRole("row", { name: /^Total/ })).toContainText("57,900.60");

  await coast.getByRole("button", { name: /every open invoice/ }).click();
  const drill = page.getByRole("region", { name: /Coast Care Pharmacy · every open invoice/ });
  await expect(drill).toContainText("INV-0197");
  await expect(drill).toContainText("INV-0205");
  await expect(drill).toContainText("2,900.60");

  // Nobody is over their limit in the seeded data.
  await main(page).getByLabel("Over limit").check();
  await expect(main(page)).toContainText("No customer matches these filters.");
  await main(page).getByLabel("Over limit").uncheck();
  await expect(coast).toBeVisible();

  const download = page.waitForEvent("download");
  await main(page).getByRole("button", { name: "Export to Excel" }).click();
  expect((await download).suggestedFilename()).toMatch(/^receivables-ageing-.*\.csv$/);
});

test("a statement run picks everyone who owes, and each one is marked sent (G2)", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await financeNav(page).getByRole("link", { name: "Credit control" }).click();
  await expect(heading(page, "Receivables ageing")).toBeVisible();
  await main(page).getByRole("link", { name: "Statement runs" }).click();
  await expect(heading(page, "Statement runs")).toBeVisible();
  await main(page).getByLabel("Statements from").fill("2026-01-01");
  await main(page).getByRole("button", { name: "Pick customers" }).click();

  await expect(heading(page, /^Statement run SR-\d{5}$/)).toBeVisible();
  await expect(main(page)).toContainText("0 of 3 sent · KES 57,900.60");
  const customers = main(page).getByRole("list", { name: "Customers" });
  const coast = customers.getByRole("listitem", { name: "Coast Care Pharmacy" });
  await expect(coast).toContainText("Balance KES 40,300.60");
  await expect(coast).toContainText("To send");
  await expect(customers.getByRole("listitem", { name: "Uhuru Clinic" })).toContainText(
    "Balance KES 8,100.00",
  );
  await coast.getByLabel("How the statement went to Coast Care Pharmacy").selectOption("whatsapp");
  await coast.getByRole("button", { name: "Mark sent" }).click();
  await expect(coast).toContainText("Sent · WhatsApp");
  await expect(coast.getByRole("button", { name: "Mark sent" })).toHaveCount(0);
  await expect(main(page)).toContainText("1 of 3 sent");
  await expectNoHorizontalScroll(page);

  await main(page).getByRole("link", { name: "Print all" }).click();
  await expect(page.getByRole("button", { name: "Print or save as PDF" })).toBeEnabled();
  await expect(page.getByText("Coast Care Pharmacy").first()).toBeVisible();
  await expect(page.getByText("Lakeview Chemists").first()).toBeVisible();
  await page.getByRole("link", { name: "Back to the run" }).click();
  await expect(heading(page, /^Statement run SR-/)).toBeVisible();
});

test("a customer's Account tab shows the ledger, and credit comes from it", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", `/customers/${UHURU}?tab=account`);
  const figures = main(page).getByRole("region", { name: "Account figures" });
  await expect(figures).toContainText("KES 8,100.00");
  await expect(figures).toContainText("3,500.00");
  const unmatched = main(page).getByRole("region", { name: "Unmatched payments and credit notes" });
  await expect(unmatched).toContainText("RCP-2026-00002");
  await expect(unmatched.getByRole("link", { name: "Match…" })).toBeVisible();
  await expect(
    main(page).getByRole("region", { name: "Open invoices" }).getByRole("table"),
  ).toContainText("INV-0236");

  // Recorded balances no longer apply: the credit tab says where the balance comes from.
  await main(page)
    .getByRole("navigation", { name: "Customer sections" })
    .getByRole("link", { name: "Credit" })
    .click();
  await expect(main(page)).toContainText("Used = ledger balance");
  await expect(main(page).getByRole("button", { name: "Record balance" })).toHaveCount(0);

  // Record a payment from the account: the form opens on the customer.
  await main(page)
    .getByRole("navigation", { name: "Customer sections" })
    .getByRole("link", { name: "Account" })
    .click();
  await figures.getByRole("link", { name: "Record payment" }).click();
  await expect(heading(page, "Record payment")).toBeVisible();
  await expect(main(page).getByLabel("Customer", { exact: true })).toHaveValue(UHURU);
  await expect(main(page)).toContainText("INV-0236");
});

test("the account is finance's: a head of branch sees credit, not the ledger", async ({ page }) => {
  await signInAs(page, "Mary Achieng", `/customers/${COAST}`);
  const tabs = main(page).getByRole("navigation", { name: "Customer sections" });
  await expect(tabs.getByRole("link", { name: "Credit" })).toBeVisible();
  await expect(tabs.getByRole("link", { name: "Account" })).toHaveCount(0);
});
