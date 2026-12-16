import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Invoices (designs F1, F2, F2p, F3d, F3, F3b, F3p; plan `finance` phase 7.7), in mock
// mode. Seeded: INV-00001 to Coast Care Pharmacy (branded, part paid), INV-00002 to Neema Mini
// Mart (plain), drafts for Uhuru Clinic and Jamii Dispensary (whose opening invoices are not
// imported, so its draft refuses to issue), and two deliveries waiting (Uhuru Clinic, Neema).
// Document details are approved: "Along ICD Road, opposite Hifadhi House, Nairobi, Kenya". Every name and amount is made up.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");
const heading = (page: Page, name: string | RegExp) =>
  page.getByRole("heading", { level: 1, name });

test("finance drafts the waiting deliveries and issues drafts together, one refused", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/finance/invoices/ready");
  await expect(heading(page, "Ready to invoice")).toBeVisible({ timeout: 15_000 });
  await expect(main(page).getByTestId("ready-row")).toHaveCount(2);
  await expect(main(page).getByTestId("draft-row")).toHaveCount(2);

  // A filter lives in the URL.
  await main(page)
    .getByRole("combobox", { name: "Customer" })
    .selectOption({ label: "Uhuru Clinic" });
  await expect(page).toHaveURL(/customer=/);
  await expect(main(page).getByTestId("ready-row")).toHaveCount(1);
  await main(page).getByRole("button", { name: "Clear filters" }).click();
  await expect(main(page).getByTestId("ready-row")).toHaveCount(2);

  await main(page).getByRole("button", { name: "Draft invoices" }).click();
  await expect(main(page).getByText("2 draft invoices made.")).toBeVisible();
  await expect(main(page).getByText("Every delivery is on an invoice.")).toBeVisible();
  await expect(main(page).getByTestId("draft-row")).toHaveCount(4);

  await main(page).getByRole("checkbox", { name: "Select every draft" }).check();
  await main(page).getByRole("button", { name: "Issue 4 selected" }).click();
  await expect(main(page).getByRole("heading", { name: "3 of 4 issued" })).toBeVisible();
  const refused = main(page).getByTestId("issue-result").filter({ hasText: "Jamii Dispensary" });
  await expect(refused).toContainText("Import the customer's opening invoices");
  await expect(main(page).getByTestId("issue-result").filter({ hasText: "INV-00003" })).toHaveCount(
    1,
  );
  await expect(main(page).getByTestId("draft-row")).toHaveCount(1);
  await expectNoHorizontalScroll(page);
});

test("an issued invoice prints plain or branded and shares to its contact", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/invoices");
  await expect(heading(page, "Invoices")).toBeVisible({ timeout: 15_000 });
  await main(page).getByRole("searchbox").fill("Neema");
  await expect(page).toHaveURL(/q=Neema/);
  await main(page)
    .getByRole("link", { name: /INV-00002/ })
    .click();
  await expect(heading(page, /INV-00002/)).toBeVisible();
  await expect(main(page)).toContainText("plain documents");
  await expect(main(page).getByRole("link", { name: "Email" })).toHaveAttribute(
    "href",
    /^mailto:neema@minimart\.example\?subject=Invoice%20INV-00002&/,
  );
  await expect(main(page).getByRole("link", { name: "WhatsApp" })).toHaveAttribute(
    "href",
    /^https:\/\/wa\.me\/254700000156\?text=/,
  );
  await expect(main(page).getByTestId("vat-by-code")).toContainText("S16");
  await expect(main(page).getByRole("region", { name: "eTIMS" })).toContainText("Pending");
  await expect(main(page).getByRole("region", { name: "Accounting" })).toContainText("SJ-");
  await expectNoHorizontalScroll(page);

  // Plain: no Medina name or contacts, the seller in small print.
  await main(page).getByRole("link", { name: "Print" }).click();
  await expect(page.locator("article[data-style=plain]")).toBeVisible();
  await expect(page.getByTestId("print-seller")).toHaveCount(0);
  await expect(page.locator("article")).not.toContainText("Nairobi");
  await expect(page.getByTestId("print-small-print")).toContainText("Seller KRA PIN: P051999888K");

  // Branded: the name, address and contacts.
  await page.goto("/finance/invoices?q=Coast");
  await main(page)
    .getByRole("link", { name: /INV-00001/ })
    .click();
  await expect(main(page)).toContainText("Part paid");
  await main(page).getByRole("link", { name: "Print" }).click();
  const seller = page.getByTestId("print-seller");
  await expect(seller).toContainText("Along ICD Road, opposite Hifadhi House, Nairobi, Kenya");
  await expect(seller).toContainText("info@medinaremedies.co.ke");
  await expect(page.getByTestId("print-total")).toHaveText("2,216.00");
});

test("finance cancels a draft with a reason and its delivery waits again", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/invoices?status=draft");
  await expect(heading(page, "Invoices")).toBeVisible({ timeout: 15_000 });
  await main(page).getByRole("link", { name: /Draft/ }).first().click();
  await expect(heading(page, /Draft invoice/)).toBeVisible();
  await expect(main(page).getByRole("region", { name: "Accounting" })).toContainText(
    "Nothing is posted until the invoice is issued.",
  );
  await main(page).getByRole("button", { name: "Cancel draft" }).click();
  const dialog = page.getByRole("dialog", { name: "Cancel this draft" });
  await expect(dialog.getByRole("button", { name: "Cancel draft" })).toBeDisabled();
  await dialog.getByLabel("Why").fill("Wrong customer");
  await dialog.getByRole("button", { name: "Cancel draft" }).click();
  await expect(dialog).toBeHidden();
  await expect(heading(page, /Cancelled/)).toBeVisible();
  await main(page).getByRole("link", { name: "Ready to invoice" }).click();
  await expect(main(page).getByTestId("ready-row")).toHaveCount(3);
});

test("the auditor reads invoices and drafts nothing", async ({ page }) => {
  await signInAs(page, "Peter Kamau", "/finance/invoices/ready");
  await expect(heading(page, "Ready to invoice")).toBeVisible({ timeout: 15_000 });
  await expect(main(page).getByTestId("ready-row")).toHaveCount(2);
  await expect(main(page).getByRole("button", { name: "Draft invoices" })).toHaveCount(0);
  await expect(main(page).getByRole("checkbox")).toHaveCount(0);
});

test("finance proposes document details; a logo over 500 KB is refused", async ({ page }) => {
  // Settings → Documents since plan purchase-order-documents E.3.
  await signInAs(page, "Joyce Otieno", "/settings/documents");
  await expect(heading(page, "Documents")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("region", { name: "In force" })).toContainText(
    "Along ICD Road, opposite Hifadhi House, Nairobi, Kenya",
  );
  const form = page.getByRole("region", { name: "Propose a change" });
  await form.getByLabel("Logo (PNG or JPEG, up to 500 KB)").setInputFiles({
    name: "logo.png",
    mimeType: "image/png",
    buffer: Buffer.alloc(600 * 1024, 1),
  });
  await expect(form.getByText("The logo must be 500 KB or smaller.")).toBeVisible();
  await form.getByLabel("Registered address").fill("P.O. Box 1, Mombasa");
  await form.getByLabel("Email").fill("accounts@medina.example");
  await form.getByRole("textbox", { name: "Comment" }).fill("Moved head office");
  await form.getByRole("button", { name: "Submit for approval" }).click();
  const pending = page.getByRole("region", { name: /Proposed change/ });
  await expect(pending).toContainText("Awaiting approval");
  await expect(pending).toContainText("P.O. Box 1, Mombasa");
  await expectNoHorizontalScroll(page);
});
