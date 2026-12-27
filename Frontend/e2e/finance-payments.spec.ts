import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Payments, the counter receipt and opening invoices (designs F5, F5s, F5c, F5cr,
// F6; plan `finance` phase 5.3), in mock mode. Seeded, all made up: Coast Care Pharmacy
// (CUS-00118) owes INV-0197 11,400.00, INV-0205 26,000.00 and INV-0231 2,900.60 (40,300.60);
// RCP-2026-00001 (M-Pesa QK7X2ABC9D) paid its INV-0168. Uhuru Clinic (CUS-00087) owes INV-0236
// 11,600.00 and has RCP-2026-00002 (3,500.00) on account. RCP-2026-00003 is Lakeview's bounced
// cheque, reversed. Opening files: kisumu-open-invoices.csv waits for the director;
// mombasa-open-invoices.csv (INV-0214, 45,000.00) is approved and waits for finance. Every
// sign-in reloads the mock data, so each persona's side is its own test; the four-eyes refusals
// themselves are proven against the API (Backend `opening_invoices.rs`).

const main = (page: Page) => page.getByRole("main");
const region = (page: Page, name: string) => page.getByRole("region", { name });
const heading = (page: Page, name: string | RegExp) =>
  page.getByRole("heading", { level: 1, name });
const sections = (page: Page) => page.getByRole("navigation", { name: "Payments" });
const allocation = (page: Page) =>
  main(page).getByRole("table", { name: /Open invoices and what this payment pays/ });

async function chooseCustomer(page: Page, search: string, label: RegExp) {
  await main(page).getByLabel("Find the customer").fill(search);
  const select = main(page).getByLabel("Customer", { exact: true });
  await expect(select.locator("option", { hasText: label })).toHaveCount(1);
  await select.selectOption({
    label: (await select.locator("option", { hasText: label }).textContent())!,
  });
}

test("finance records an M-Pesa payment, oldest invoice first, and is warned of a duplicate code", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Payments", exact: true })
    .click();
  await expect(heading(page, "Payments")).toBeVisible();
  const list = main(page).getByRole("table", { name: /Payments, newest first/ });
  await expect(list.getByRole("row", { name: /RCP-2026-00003/ })).toContainText("Reversed");
  await expect(list.getByRole("row", { name: /RCP-2026-00002/ })).toContainText("On account");
  await expectNoHorizontalScroll(page);

  await sections(page).getByRole("link", { name: "Record payment" }).click();
  await expect(heading(page, "Record payment")).toBeVisible();
  await chooseCustomer(page, "Coast", /Coast Care Pharmacy/);
  await expect(allocation(page).getByRole("row")).toHaveCount(4);
  await main(page).getByLabel("Amount (KES)").fill("30,000");
  await main(page).getByLabel("M-Pesa code").fill("QL3M8XYZ1A");

  // Oldest first: INV-0197 in full, then 18,600.00 of INV-0205.
  await expect(main(page).getByLabel("Allocate to INV-0197")).toHaveValue("11400.00");
  await expect(main(page).getByLabel("Allocate to INV-0205")).toHaveValue("18600.00");
  await expect(main(page).getByLabel("Allocate to INV-0231")).toHaveValue("0.00");
  await expect(main(page)).toContainText("40,300.60 → 10,300.60");
  const accounting = main(page).locator("details", { hasText: "Accounting" }).first();
  await accounting.locator("summary").click();
  await expect(accounting).toContainText("Balanced ✓");
  await expect(accounting).toContainText("matched to 2 invoices");
  await expectNoHorizontalScroll(page);

  // Change it by hand: the rest stays on account; resetting brings oldest first back.
  await main(page).getByLabel("Allocate to INV-0205").fill("10000");
  await expect(main(page)).toContainText("KES 8,600.00 is not allocated");
  await main(page).getByRole("button", { name: "Reset to oldest first" }).click();
  await expect(main(page).getByLabel("Allocate to INV-0205")).toHaveValue("18600.00");

  await main(page).getByRole("button", { name: "Save payment" }).click();
  const drawer = page.getByRole("dialog", { name: /RCP-2026-00005 · Coast Care Pharmacy/ });
  await expect(drawer).toBeVisible();
  await expect(drawer).toContainText("Allocated");
  const matched = drawer.getByRole("table", { name: "Invoices this payment is matched to" });
  await expect(matched).toContainText("INV-0197");
  await expect(matched).toContainText("18,600.00");
  await drawer.getByRole("button", { name: "Close" }).click();

  // The same M-Pesa code again: warned live, saved only once confirmed.
  await sections(page).getByRole("link", { name: "Record payment" }).click();
  await chooseCustomer(page, "Coast", /Coast Care Pharmacy/);
  await main(page).getByLabel("Amount (KES)").fill("500");
  await main(page).getByLabel("M-Pesa code").fill("QK7X2ABC9D");
  await expect(
    main(page).getByText(/QK7X2ABC9D is already recorded on .* as RCP-2026-00001/),
  ).toBeVisible();
  await main(page).getByRole("button", { name: "Save payment" }).click();
  await expect(
    main(page).getByText("Tick this if it really is a different payment."),
  ).toBeVisible();
  await main(page).getByLabel("This is a different payment with the same reference").check();
  await main(page).getByRole("button", { name: "Save payment" }).click();
  await expect(page.getByRole("dialog", { name: /RCP-2026-00006/ })).toBeVisible();
});

test("finance settles an invoice with a payment and a withholding certificate, then re-allocates and reverses", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Payments", exact: true })
    .click();
  await sections(page).getByRole("link", { name: "Record payment" }).click();
  await chooseCustomer(page, "Uhuru", /Uhuru Clinic/);
  await main(page).getByText("Bank transfer", { exact: true }).click();
  await main(page).getByLabel("Amount (KES)").fill("11400");
  await main(page).getByLabel("Bank reference").fill("FT26345XXXXX");
  await main(page).getByText("Withholding certificate", { exact: false }).first().click();
  await main(page).getByLabel("Certificate no.").fill("WHT-0007");
  await main(page).getByLabel("Amount withheld (KES)").fill("200");
  await expect(main(page).getByLabel("Allocate to INV-0236")).toHaveValue("11600.00");
  await expect(main(page)).toContainText("11,600.00 → 0.00");
  const accounting = main(page).locator("details", { hasText: "Accounting" }).last();
  await accounting.locator("summary").click();
  await expect(accounting).toContainText("VAT withheld by customers");
  await expect(accounting).toContainText("Balanced ✓");
  await main(page).getByRole("button", { name: "Save payment" }).click();
  const paid = page.getByRole("dialog", { name: /RCP-2026-00005 · Uhuru Clinic/ });
  await expect(paid).toContainText("WHT-0007");
  await expect(paid).toContainText("11,600.00");
  await paid.getByRole("button", { name: "Close" }).click();

  // The payment on account: re-allocating finds nothing open now; reversing needs a reason.
  await main(page).getByLabel("Status").selectOption("on_account");
  await main(page).getByRole("link", { name: "RCP-2026-00002" }).click();
  const drawer = page.getByRole("dialog", { name: /RCP-2026-00002/ });
  await expect(drawer).toContainText("No invoice yet: the whole payment is on account.");
  await drawer.getByRole("button", { name: "Reverse…" }).click();
  const reverse = page.getByRole("dialog", { name: "Reverse RCP-2026-00002" });
  await reverse.getByRole("button", { name: "Reverse payment" }).click();
  await expect(reverse.getByText("Say why the payment is reversed.")).toBeVisible();
  await reverse.getByLabel("Reason").fill("Paid twice by mistake, refunded");
  await reverse.getByRole("button", { name: "Reverse payment" }).click();
  await expect(reverse).toHaveCount(0);
  await expect(drawer).toContainText("Reversed by Joyce Otieno");
  await expect(drawer.getByRole("button", { name: "Re-allocate" })).toHaveCount(0);
});

test("finance says why a cheque is reversed: bounced or entered in error", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Payments", exact: true })
    .click();
  await sections(page).getByRole("link", { name: "Record payment" }).click();
  await chooseCustomer(page, "Uhuru", /Uhuru Clinic/);
  await main(page).getByText("Cheque", { exact: true }).click();
  await main(page).getByLabel("Amount (KES)").fill("1000");
  await main(page).getByLabel("Cheque no.").fill("004700");
  await main(page).getByLabel("Bank", { exact: true }).fill("KCB");
  await main(page).getByLabel("Cheque date").fill(new Date().toISOString().slice(0, 10));
  await main(page).getByRole("button", { name: "Save payment" }).click();
  const drawer = page.getByRole("dialog", { name: /RCP-2026-00005 · Uhuru Clinic/ });
  await expect(drawer).toBeVisible();

  // A cheque must say why: only a bounce counts against the customer.
  await drawer.getByRole("button", { name: "Reverse…" }).click();
  const reverse = page.getByRole("dialog", { name: "Reverse RCP-2026-00005" });
  await reverse.getByLabel("Reason").fill("Returned unpaid by KCB");
  await reverse.getByRole("button", { name: "Reverse payment" }).click();
  await expect(reverse.getByText("Choose bounced or entered in error.")).toBeVisible();
  await reverse.getByRole("radio", { name: /^Bounced/ }).check();
  await reverse.getByRole("button", { name: "Reverse payment" }).click();
  await expect(reverse).toHaveCount(0);
  await expect(drawer).toContainText("Reversed by Joyce Otieno (bounced cheque)");
});

test("finance re-allocates a payment to the invoices the customer names", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Payments", exact: true })
    .click();
  await main(page).getByRole("link", { name: "RCP-2026-00002" }).click();
  const drawer = page.getByRole("dialog", { name: /RCP-2026-00002/ });
  await drawer.getByRole("button", { name: "Re-allocate" }).click();
  const dialog = page.getByRole("dialog", { name: "Re-allocate RCP-2026-00002" });
  await dialog.getByLabel("Allocate to INV-0236").fill("4000");
  await expect(dialog.getByText("More than the payment (KES 3,500.00).")).toBeVisible();
  await dialog.getByLabel("Allocate to INV-0236").fill("3500");
  await dialog.getByRole("button", { name: "Save allocation" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(
    drawer.getByRole("table", { name: "Invoices this payment is matched to" }),
  ).toContainText("INV-0236");
  await expect(drawer.getByText("Allocated", { exact: true }).first()).toBeVisible();
});

test("the counter takes cash, prints an 80 mm receipt and shows no accounting", async ({
  page,
}) => {
  await signInAs(page, "Mary Achieng", "/workspace");
  await main(page)
    .getByRole("link", { name: /Finance/ })
    .first()
    .click();
  await expect(heading(page, /Take payment · Mombasa branch/)).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Finance sections" })).not.toContainText(
    "Journals",
  );
  await chooseCustomer(page, "Coast", /Coast Care Pharmacy/);
  await main(page).getByLabel("Amount received (KES)").fill("5000");
  await main(page).getByLabel("Paid by").fill("Juma Bakari");
  await expect(main(page)).toContainText(
    "Goes to the oldest invoice: INV-0197 (11,400.00 → 6,400.00)",
  );
  await expect(main(page)).toContainText("Balance 40,300.60 → 35,300.60");
  await expect(main(page).getByText("Accounting")).toHaveCount(0);
  await expectNoHorizontalScroll(page);

  await main(page).getByRole("button", { name: "Save & print receipt" }).click();
  const slip = page.getByRole("article", { name: "Receipt RCP-2026-00005" });
  await expect(slip).toContainText("PAYMENT RECEIPT");
  await expect(slip).toContainText("Coast Care Pharmacy");
  await expect(slip).toContainText("Juma Bakari");
  await expect(slip).toContainText("KES 5,000.00");
  await expect(slip).toContainText("Served by Mary Achieng");
  await expect(slip).not.toContainText("Receivables");
  await expect(page.getByRole("button", { name: "Print" })).toBeVisible();
  await expect(page.getByRole("link", { name: "WhatsApp" })).toHaveAttribute(
    "href",
    /^https:\/\/wa\.me\/\?text=.*RCP-2026-00005/,
  );
  await page.getByRole("link", { name: "Back to the counter" }).click();
  await expect(region(page, "Today at this counter")).toContainText("RCP-2026-00005");
});

test("the director approves an opening invoice file finance checked", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/finance/opening-invoices");
  await expect(heading(page, "Opening invoices")).toBeVisible();
  await expect(main(page).getByRole("button", { name: "Check file" })).toHaveCount(0);
  await main(page).getByRole("link", { name: "kisumu-open-invoices.csv" }).click();
  const decision = region(page, "Decision");
  await expect(main(page)).toContainText("no customer has the code CUS-09999");
  await decision.getByRole("button", { name: "Send back" }).click();
  await expect(decision.getByText("Say why you send it back.")).toBeVisible();
  await decision.getByRole("button", { name: "Approve" }).click();
  await expect(main(page).getByText("Approved. Finance applies it.")).toBeVisible();
  await expect(
    main(page).locator("section").filter({ hasText: "kisumu-open-invoices.csv" }).first(),
  ).toContainText("Approved, not applied");
  await expectNoHorizontalScroll(page);
});

test("finance applies an approved opening file and pays the invoice it brought in", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Payments", exact: true })
    .click();
  await sections(page).getByRole("link", { name: "Opening invoices" }).click();
  await expect(heading(page, "Opening invoices")).toBeVisible();

  // The file waiting for the director: finance can't decide it.
  await main(page).getByRole("link", { name: "kisumu-open-invoices.csv" }).click();
  await expect(
    main(page).getByText("Waiting for the director to approve or send it back."),
  ).toBeVisible();

  await main(page).getByRole("link", { name: "mombasa-open-invoices.csv" }).click();
  await expect(main(page)).toContainText("INV-0168 was brought in already");
  await main(page).getByRole("button", { name: "Bring in 1 invoice" }).click();
  await expect(main(page).getByText(/1 invoice brought in/)).toBeVisible();

  await sections(page).getByRole("link", { name: "Record payment" }).click();
  await chooseCustomer(page, "Coast", /Coast Care Pharmacy/);
  await expect(allocation(page)).toContainText("INV-0214");
  await expect(main(page)).toContainText("85,300.60");
});
