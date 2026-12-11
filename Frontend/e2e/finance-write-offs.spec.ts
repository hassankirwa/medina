import { expect, test, type Locator, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Write-offs (plan `finance` phase 8.9; design F12), in mock mode. Seeded: Joyce Otieno
// (finance) asked to write off Lakeview Chemists' INV-0160 (9,500.00) with two files of
// evidence, awaiting the director; WO-2026-00001 on Coast Care's INV-00001 (1,500.00) was
// posted and then reversed. Approval posts the next number, WO-2026-00002. Every sign-in
// reloads the mock data: each test signs in once.

const main = (page: Page) => page.getByRole("main");

async function chooseCustomer(scope: Locator, search: string, label: RegExp) {
  await scope.getByLabel("Find the customer").fill(search);
  const select = scope.getByLabel("Customer", { exact: true });
  await expect(select.locator("option", { hasText: label })).toHaveCount(1);
  await select.selectOption({
    label: (await select.locator("option", { hasText: label }).textContent())!,
  });
}

test("the director approves a write-off and blocks the customer", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/finance/write-offs");
  await expect(page.getByRole("heading", { level: 1, name: "Write-offs" })).toBeVisible();
  const list = page.getByRole("list", { name: "Write-offs" });
  await expect(list.getByRole("listitem")).toHaveCount(2);
  await expect(list.getByRole("listitem").first()).toContainText("Awaiting approval");
  await page.getByRole("button", { name: "Reversed" }).click();
  await expect(page).toHaveURL(/status=reversed/);
  await expect(list.getByRole("listitem")).toHaveCount(1);
  await expect(list).toContainText("WO-2026-00001");
  await page.getByRole("button", { name: "All" }).click();

  await list.getByRole("link", { name: /Lakeview Chemists/ }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: "Write-off request · Lakeview Chemists" }),
  ).toBeVisible();
  await expect(page.getByRole("list", { name: "Evidence" }).getByRole("listitem")).toHaveCount(2);
  const accounting = main(page).locator("details").filter({ hasText: "Accounting" });
  await expect(accounting).toContainText("Will post");
  await expect(accounting).toContainText("6100 Bad debts");
  await expect(accounting).toContainText("matched to INV-0160");
  await expectNoHorizontalScroll(page);

  const decision = page.getByRole("region", { name: "Decision" });
  await decision.getByRole("button", { name: "Reject" }).click();
  await expect(decision.getByText("Say why you reject it.")).toBeVisible();
  await decision.getByLabel("Comment").fill("Approved. Keep the account blocked.");
  await decision.getByLabel("Also block the customer").check();
  await decision.getByRole("button", { name: "Approve & post write-off" }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: "WO-2026-00002 · Lakeview Chemists" }),
  ).toBeVisible();
  await expect(main(page).getByText("Posted", { exact: true }).first()).toBeVisible();
  await expect(accounting).toContainText("Posted");
  await expect(page.getByRole("status").filter({ hasText: "Customer blocked." })).toBeVisible();

  // The customer is blocked through the Customers command.
  await main(page).getByRole("link", { name: "Lakeview Chemists · CUS-00131" }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: "Lakeview Chemists · credit" }),
  ).toBeVisible();
  await expect(main(page).getByText("Blocked", { exact: true }).first()).toBeVisible();
});

test("the maker can't decide their own write-off, and requests another with evidence", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/finance/write-offs");
  await page
    .getByRole("list", { name: "Write-offs" })
    .getByRole("link", { name: /Lakeview Chemists/ })
    .click();
  const decision = page.getByRole("region", { name: "Decision" });
  await expect(decision.getByText("You created this. Another approver must decide.")).toBeVisible();
  await expect(decision.getByRole("button", { name: "Approve & post write-off" })).toBeDisabled();

  await page.goto("/finance/write-offs/new");
  await expect(page.getByRole("heading", { level: 1, name: "Request a write-off" })).toBeVisible();
  const form = page.getByRole("region", { name: "Request" });
  await form.getByRole("button", { name: "Send for approval" }).click();
  await expect(form.getByText("Choose the customer.")).toBeVisible();
  await chooseCustomer(form, "Coast", /Coast Care Pharmacy/);
  const invoices = form.getByRole("table", { name: "Open invoices to write off" });
  await invoices.getByRole("checkbox", { name: "INV-0197" }).check();
  await invoices.getByLabel("Write off from INV-0197").fill("12,000");
  await form.getByLabel("Evidence").setInputFiles([
    { name: "letter.pdf", mimeType: "application/pdf", buffer: Buffer.from("%PDF-1.4 letter") },
    { name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("not evidence") },
  ]);
  await form.getByRole("button", { name: "Send for approval" }).click();
  await expect(form.getByText("At most the balance due, 11400.00.")).toBeVisible();
  await expect(form.getByText("Say why the debt can't be collected.")).toBeVisible();
  await expect(form.getByText("notes.txt: only PDF, JPG or PNG.").first()).toBeVisible();
  await invoices.getByLabel("Write off from INV-0197").fill("11,400");
  await form.getByLabel("Reason (required)").fill("Branch closed; debt sold to no one");
  await form
    .getByRole("list", { name: "Evidence to upload" })
    .getByRole("listitem")
    .filter({ hasText: "notes.txt" })
    .getByRole("button", { name: "Remove" })
    .click();
  await expect(form).toContainText("Total KES 11,400.00");
  await expectNoHorizontalScroll(page);
  await form.getByRole("button", { name: "Send for approval" }).click();

  await expect(
    page.getByRole("heading", { level: 1, name: "Write-off request · Coast Care Pharmacy" }),
  ).toBeVisible();
  await expect(page.getByRole("list", { name: "Evidence" })).toContainText("letter.pdf");
  await expect(main(page).getByText("Awaiting approval").first()).toBeVisible();
  await page.getByRole("button", { name: "Withdraw" }).click();
  await expect(main(page).getByText("Withdrawn").first()).toBeVisible();
});

test("a posted write-off is undone only by reversal, and the invoice shows its write-offs", async ({
  page,
}) => {
  // The super administrator holds finance.manage and finance.approve but is not the maker.
  await signInAs(page, "Neema Wambui", "/finance/write-offs");
  await page
    .getByRole("list", { name: "Write-offs" })
    .getByRole("link", { name: /Lakeview Chemists/ })
    .click();
  const decision = page.getByRole("region", { name: "Decision" });
  await decision.getByRole("button", { name: "Approve & post write-off" }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: "WO-2026-00002 · Lakeview Chemists" }),
  ).toBeVisible();

  await page.getByRole("button", { name: "Reverse" }).click();
  const dialog = page.getByRole("dialog", { name: "Reverse WO-2026-00002" });
  await dialog.getByRole("button", { name: "Reverse write-off" }).click();
  await expect(dialog.getByText("Say why it is reversed.")).toBeVisible();
  await dialog.getByLabel("Reason (required)").fill("Customer paid by bank transfer after all");
  await dialog.getByRole("button", { name: "Reverse write-off" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(main(page).getByText("Reversed", { exact: true }).first()).toBeVisible();
  await expect(main(page)).toContainText("Customer paid by bank transfer after all");
  const lines = main(page).getByRole("table", { name: "Invoices written off" });
  await expect(lines.getByRole("row", { name: /INV-0160/ })).toContainText("9,500.00");

  await page.goto("/finance/invoices?q=Coast");
  await main(page)
    .getByRole("link", { name: /INV-00001/ })
    .click();
  const writeOffs = page.getByRole("region", { name: "Write-offs" });
  await expect(writeOffs).toContainText("WO-2026-00001");
  await expect(writeOffs).toContainText("Reversed");
});

test("VAT relief is asked on a posted write-off and blocks its reversal (G4)", async ({ page }) => {
  // Hassan Kirwa holds every finance permission: he approves Joyce's write-off, then asks for
  // the VAT back himself, so another approver must decide it. The demo claims relief; the
  // mock takes its seeded invoices as standard-rated: 9,500.00 carries 1,310.34 of VAT.
  await signInAs(page, "Hassan Kirwa", "/finance/write-offs");
  await page
    .getByRole("list", { name: "Write-offs" })
    .getByRole("link", { name: /Lakeview Chemists/ })
    .click();
  const decision = page.getByRole("region", { name: "Decision" });
  await decision.getByRole("button", { name: "Approve & post write-off" }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: "WO-2026-00002 · Lakeview Chemists" }),
  ).toBeVisible();

  const relief = page.getByRole("region", { name: "VAT relief" });
  const ask = relief.getByRole("form", { name: "Claim VAT relief" });
  await ask.getByRole("button", { name: "Ask the director to claim VAT relief" }).click();
  await expect(ask.getByText("Say what shows the customer is insolvent.")).toBeVisible();
  await ask.getByLabel("What shows it (required)").fill("Gazette notice 4521: winding-up order");
  await ask.getByRole("button", { name: "Ask the director to claim VAT relief" }).click();

  const claim = relief.getByRole("article", { name: "VAT relief request" });
  await expect(claim).toContainText("Awaiting approval");
  await expect(claim).toContainText("VAT KES 1,310.34");
  await expect(claim.getByRole("row", { name: /INV-0160/ })).toContainText("1,310.34");
  await expect(claim.getByText("You asked for this. Another approver must decide.")).toBeVisible();
  await expect(claim.getByRole("button", { name: "Approve & post relief" })).toBeDisabled();
  await expect(ask).toHaveCount(0);
  // A live claim keeps the write-off from being reversed.
  await expect(page.getByRole("button", { name: "Reverse" })).toBeDisabled();
  await expectNoHorizontalScroll(page);

  await claim.getByRole("button", { name: "Withdraw" }).click();
  await expect(claim).toContainText("Withdrawn");
  await expect(page.getByRole("button", { name: "Reverse" })).toBeEnabled();
  await expect(relief.getByRole("form", { name: "Claim VAT relief" })).toBeVisible();
});
