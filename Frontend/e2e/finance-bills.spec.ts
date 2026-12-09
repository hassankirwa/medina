import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Bills (designs P1, P2; plan `finance` phase 4.2), in mock mode. Seeded, all made
// up: BILL-2026-00001 (Cosmos Pharma, posted as JE-2026-00001); BILL-2026-00002 (Synthetic
// Supplies, SS-INV-1188, posted as JE-2026-00007); a Synthetic Supplies draft
// SS-INV-1203 billing cetirizine at 365.00 against 350.00 received; SS-INV-1197 billing 12
// cartons of ORS against 10 received, accepted and awaiting the director; and Synthetic
// Supplies' posted receipt GRN-00001 (4 at 1,250.00) still to bill. Sample tax S16 is 16%.
// Every sign-in reloads the mock data, so each persona's side is its own test; the four-eyes
// refusals themselves are proven against the API (Backend `supplier_bills.rs`).

const main = (page: Page) => page.getByRole("main");
const bills = (page: Page) => main(page).getByRole("table", { name: /Supplier bills/ });
const preview = (page: Page) => main(page).getByRole("table", { name: "Entry preview" });
const nextStep = (page: Page) => page.getByRole("region", { name: "Next step" });

test("finance enters a bill from a receipt and submits a dearer price", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Bills" })
    .click();
  await expect(page.getByRole("heading", { level: 1, name: "Supplier bills" })).toBeVisible();
  await expect(bills(page)).toContainText("BILL-2026-00001");
  await expect(bills(page)).toContainText("Differences to decide");
  await page.getByRole("checkbox", { name: "Exceptions" }).check();
  await expect(bills(page).getByRole("row")).toHaveCount(2);
  await expect(bills(page)).toContainText("SS-INV-1203");
  await expectNoHorizontalScroll(page);

  await main(page).getByRole("link", { name: "Enter a bill" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Enter a bill" })).toBeVisible();
  await page
    .getByLabel("Supplier", { exact: true })
    .selectOption({ label: "Synthetic Supplies Ltd" });
  await page.getByRole("checkbox", { name: /GRN-00001/ }).check();
  await page.getByLabel("Invoice number").fill("SS-INV-1210");
  await expect(page.getByLabel("Tax code for every line")).toHaveValue("S16");
  await page.getByRole("button", { name: "Match the lines" }).click();

  await expect(page.getByRole("heading", { level: 1, name: "Draft bill" })).toBeVisible();
  await expect(main(page).getByText("Matched", { exact: true })).toBeVisible();
  await expect(preview(page)).toContainText("5,000.00");
  await expect(preview(page)).toContainText("800.00");
  await expect(preview(page)).toContainText("5,800.00");

  await page.getByLabel("Billed price, line 1").fill("1300");
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(main(page).getByText(/Billed 1300\.00, received at 1,250\.00\./)).toBeVisible();
  await expect(main(page).getByText("Differences to decide", { exact: true })).toBeVisible();
  await expect(nextStep(page).getByRole("button", { name: "Post bill" })).toBeDisabled();

  await page
    .getByLabel("Decision, line 1")
    .selectOption({ label: "Accept the supplier's figures (needs approval)" });
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(preview(page)).toContainText("5100");
  await expect(preview(page)).toContainText("6,032.00");
  await nextStep(page).getByRole("button", { name: "Submit for approval" }).click();
  await expect(main(page).getByText("Awaiting approval", { exact: true })).toBeVisible();
  await expect(nextStep(page).getByRole("button", { name: "Approve" })).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});

test("finance pays for what was received and posts the bill", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/bills");
  await bills(page)
    .getByRole("row", { name: /SS-INV-1203/ })
    .getByRole("link")
    .click();
  await expect(page.getByRole("heading", { level: 1, name: "Draft bill" })).toBeVisible();
  await expect(main(page).getByText(/Billed 365\.00, received at 350\.00\./)).toBeVisible();
  await expect(nextStep(page).getByRole("button", { name: "Post bill" })).toBeDisabled();

  await page.getByLabel("Decision, line 1").selectOption({ label: "Hold" });
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(main(page).getByText("say why the line is held or disputed")).toBeVisible();

  await page
    .getByLabel("Decision, line 1")
    .selectOption({ label: "Pay for what was received only" });
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(main(page).getByText("Differences decided", { exact: true })).toBeVisible();
  await expect(preview(page)).toContainText("18,908.00");
  await nextStep(page).getByRole("button", { name: "Post bill" }).click();

  await expect(page.getByRole("heading", { level: 1, name: "BILL-2026-00003" })).toBeVisible();
  await page.getByRole("link", { name: "JE-2026-00014" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /JE-2026-00014/ })).toBeVisible();
  await expect(main(page)).toContainText("Synthetic Supplies Ltd");
  await expect(main(page)).toContainText("18,908.00");
  await expectNoHorizontalScroll(page);
});

test("the director approves an accepted short delivery", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/finance/bills");
  await expect(main(page).getByRole("link", { name: "Enter a bill" })).toHaveCount(0);
  await bills(page)
    .getByRole("row", { name: /SS-INV-1197/ })
    .getByRole("link")
    .click();
  await expect(main(page).getByText("Awaiting approval", { exact: true })).toBeVisible();
  await expect(main(page).getByText(/Billed 12, received 10\./)).toBeVisible();
  await expect(nextStep(page).getByRole("button", { name: "Post bill" })).toHaveCount(0);

  await nextStep(page).getByRole("button", { name: "Send back" }).click();
  await expect(nextStep(page).getByText("Say why you send it back.")).toBeVisible();
  await nextStep(page).getByLabel("Comment").fill("Short delivery confirmed with the supplier");
  await nextStep(page).getByRole("button", { name: "Approve" }).click();
  await expect(main(page).locator("header").getByText("Approved", { exact: true })).toBeVisible();
  await expect(page.getByRole("region", { name: "History" })).toContainText(
    "Short delivery confirmed with the supplier",
  );
  await expectNoHorizontalScroll(page);
});

test("the auditor reads a posted bill and its entry", async ({ page }) => {
  await signInAs(page, "Peter Kamau", "/finance/bills");
  await expect(main(page).getByRole("link", { name: "Enter a bill" })).toHaveCount(0);
  await bills(page).getByRole("link", { name: "BILL-2026-00001" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "BILL-2026-00001" })).toBeVisible();
  await expect(main(page)).toContainText("Cosmos Pharma (synthetic)");
  await expect(nextStep(page)).toHaveCount(0);
  await page.getByRole("link", { name: "JE-2026-00001" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /JE-2026-00001/ })).toBeVisible();
  await expectNoHorizontalScroll(page);
});
