import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Payment runs and supplier ageing (designs P3, P3p, P4; plan `finance` phase 4.4),
// in mock mode. Seeded, all made up: BILL-2026-00001 (Cosmos Pharma, 88,200.00) on
// PR-2026-00001, approved by the director; BILL-2026-00002 (Synthetic Supplies, invoice
// SS-INV-1188, 20,880.00, ten days overdue) on PR-2026-00002, awaiting approval. Every sign-in
// reloads the mock data, so each persona's side is its own test; the four-eyes refusals
// themselves are proven against the API (Backend `supplier_bills.rs`).

const main = (page: Page) => page.getByRole("main");
const region = (page: Page, name: string) => page.getByRole("region", { name });
const runs = (page: Page) => main(page).getByRole("table", { name: /Payment runs/ });
// In-app: a reload would reset the mock data.
const toRuns = (page: Page) =>
  page
    .getByRole("navigation", { name: "Payables" })
    .getByRole("link", { name: "Payment runs" })
    .click();
const heading = (page: Page, name: string | RegExp) =>
  page.getByRole("heading", { level: 1, name });

test("finance pays an approved run, cancels one and proposes the next", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/bills");
  await toRuns(page);
  await expect(heading(page, "Payment runs")).toBeVisible();
  await expect(runs(page).getByRole("row", { name: /PR-2026-00001/ })).toContainText("Approved");
  await expect(runs(page).getByRole("row", { name: /PR-2026-00002/ })).toContainText(
    "Awaiting approval",
  );
  await expectNoHorizontalScroll(page);

  // Pay the approved run with the bank's reference.
  await runs(page).getByRole("link", { name: "PR-2026-00001" }).click();
  await expect(heading(page, "Payment run PR-2026-00001")).toBeVisible();
  await expect(region(page, "Decision")).toHaveCount(0);
  await region(page, "Mark paid")
    .getByLabel("Reference, Cosmos Pharma (synthetic)")
    .fill("FT26344");
  await region(page, "Mark paid").getByRole("button", { name: "Mark paid" }).click();
  await expect(main(page).locator("header").getByText("Paid", { exact: true })).toBeVisible();
  const suppliers = region(page, "Suppliers and bills");
  await expect(suppliers).toContainText("reference FT26344");
  await expect(suppliers.getByRole("link", { name: "JE-2026-00008" })).toBeVisible();
  await expectNoHorizontalScroll(page);

  // The remittance advice: the PDF downloads; the printable page shows the same facts.
  const download = page.waitForEvent("download");
  await suppliers.getByRole("button", { name: /Remittance PDF/ }).click();
  expect((await download).suggestedFilename()).toBe("remittance-PR-2026-00001-SUP-COSMOS.pdf");
  await suppliers.getByRole("link", { name: /Printable remittance/ }).click();
  await expect(heading(page, "Remittance advice")).toBeVisible();
  await expect(page.getByRole("table", { name: "Bills paid" })).toContainText("CP-77120");
  await expect(page.getByText("KES 88,200.00")).toBeVisible();
  await expect(page.getByText("FT26344")).toBeVisible();
  await expect(page.getByRole("button", { name: "Print" })).toBeVisible();
  await expectNoHorizontalScroll(page);
  await page.getByRole("link", { name: "Back to PR-2026-00001" }).click();

  // The run awaiting approval: finance can't approve it; cancelling needs a reason.
  await toRuns(page);
  await runs(page).getByRole("link", { name: "PR-2026-00002" }).click();
  await expect(heading(page, "Payment run PR-2026-00002")).toBeVisible();
  await expect(region(page, "Decision")).toHaveCount(0);
  const waiting = region(page, "Waiting for approval");
  await waiting.getByRole("button", { name: "Cancel run" }).click();
  await expect(waiting.getByText("Say why you cancel it.")).toBeVisible();
  await waiting.getByLabel("Reason to cancel").fill("Pay with next week's run");
  await waiting.getByRole("button", { name: "Cancel run" }).click();
  await expect(main(page).locator("header").getByText("Cancelled", { exact: true })).toBeVisible();

  // Its bill is free again: propose a new run for it.
  await toRuns(page);
  await main(page).getByRole("link", { name: "Propose a run" }).click();
  await expect(heading(page, "Propose a payment run")).toBeVisible();
  await expect(main(page).getByLabel("Pay from")).toHaveValue(/.+/);
  const bill = main(page).getByRole("checkbox", { name: /BILL-2026-00002/ });
  await expect(bill).toBeChecked();
  await expect(main(page)).toContainText("1 supplier · 1 bill");
  await expect(main(page)).toContainText("Total KES 20,880.00");
  await bill.uncheck();
  await main(page).getByRole("button", { name: "Send for approval" }).click();
  await expect(main(page).getByText("Tick at least one bill.")).toBeVisible();
  await bill.check();
  await main(page).getByLabel("Note for the approver").fill("Overdue: please approve today");
  await main(page).getByRole("button", { name: "Send for approval" }).click();
  await expect(heading(page, "Payment run PR-2026-00003")).toBeVisible();
  await expect(main(page).locator("header")).toContainText("Awaiting approval");
  await expect(main(page)).toContainText("Overdue: please approve today");
  await expectNoHorizontalScroll(page);
});

test("the director approves a run from My Tasks", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/tasks?type=payment_run");
  await main(page)
    .getByRole("link", { name: /PR-2026-00002/ })
    .first()
    .click();
  await expect(heading(page, "Payment run PR-2026-00002")).toBeVisible({ timeout: 15_000 });
  await expect(main(page)).toContainText("KES 20,880.00");
  await expect(region(page, "Mark paid")).toHaveCount(0);
  const decision = region(page, "Decision");
  await decision.getByRole("button", { name: "Send back" }).click();
  await expect(decision.getByText("Say why you send it back.")).toBeVisible();
  await decision.getByLabel("Comment").fill("OK to pay on Friday");
  await decision.getByRole("button", { name: "Approve run" }).click();
  await expect(main(page).locator("header").getByText("Approved", { exact: true })).toBeVisible();
  await expect(region(page, "History")).toContainText("OK to pay on Friday");
  await expectNoHorizontalScroll(page);
});

test("the auditor reads supplier ageing and checks a statement", async ({ page }) => {
  await signInAs(page, "Peter Kamau", "/finance/payables/ageing");
  await expect(heading(page, /Supplier ageing/)).toBeVisible({ timeout: 15_000 });
  const ageing = main(page).getByRole("table", { name: /Supplier ageing/ });
  const synthetic = ageing.getByRole("row", { name: /Synthetic Supplies/ });
  // Ten days overdue: in the 1–30 band.
  await expect(synthetic.getByRole("cell").nth(1)).toHaveText("20,880.00");
  await expect(ageing.getByRole("row", { name: /Cosmos Pharma/ })).toContainText("88,200.00");
  await expect(ageing.getByRole("row", { name: /Total/ })).toContainText("109,080.00");
  await expectNoHorizontalScroll(page);

  // Their statement says 25,000.00: 4,120.00 more than Medina has posted.
  const check = region(page, "Check against a supplier statement");
  await check.getByLabel("Supplier").selectOption({ label: "Synthetic Supplies Ltd" });
  await check.getByLabel("Their statement balance").fill("25,000.00");
  await expect(check).toContainText("KES 4,120.00");
  await expect(check).toContainText("claims more than Medina has posted");
  await expect(check.getByRole("table", { name: /Open items/ })).toContainText("SS-INV-1188");
  await check.getByLabel("Their statement balance").fill("12.345");
  await expect(check.getByText("Type an amount such as 266,350.00.")).toBeVisible();

  // The auditor reads runs but takes no step.
  await toRuns(page);
  await runs(page).getByRole("link", { name: "PR-2026-00002" }).click();
  await expect(heading(page, "Payment run PR-2026-00002")).toBeVisible();
  await expect(region(page, "Decision")).toHaveCount(0);
  await expect(region(page, "Waiting for approval")).toHaveCount(0);
});
