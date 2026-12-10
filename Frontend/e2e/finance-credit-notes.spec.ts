import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Credit notes (design F4; plan `finance` phase 7.8; gate Q2), in mock mode. Seeded:
// Joyce Otieno (finance) raised a credit for one damaged box on INV-00001 (Coast Care Pharmacy,
// KES 371.20 with VAT, KES 1,016.00 still due) and submitted it; it waits for the director.
// Samuel Mutua is a sales supervisor at Mombasa. Every name and amount is made up.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");
const heading = (page: Page, name: string | RegExp) =>
  page.getByRole("heading", { level: 1, name });

test("the director opens the credit note from My Tasks and approves it", async ({
  page,
  isMobile,
}) => {
  await signInAs(page, "Grace Wanjiku", "/tasks");
  await expect(heading(page, /My Tasks/)).toBeVisible({ timeout: 15_000 });
  const row = main(page)
    .getByTestId(isMobile ? "task-card" : "task-row")
    .filter({ hasText: "Credit note on INV-00001" });
  await expect(row).toContainText("Coast Care Pharmacy");
  await row.getByRole("link").first().click();
  await expect(page).toHaveURL(/\/finance\/credit-notes\/[0-9a-f-]+$/);
  await expect(heading(page, /Draft credit note/)).toBeVisible();
  await expect(main(page)).toContainText("Awaiting approval");
  await expect(main(page).getByTestId("credit-total")).toHaveText("371.20");

  await main(page).getByRole("button", { name: "Approve and post" }).click();
  const dialog = page.getByRole("dialog", { name: /Approve and post/ });
  await dialog.getByRole("button", { name: "Approve and post" }).click();
  await expect(dialog).toBeHidden();
  await expect(heading(page, /CN-00001/)).toBeVisible();
  const settled = main(page).getByTestId("settlement");
  await expect(settled).toContainText("Applied to INV-00001: KES 371.20");
  await expect(settled).toContainText("Kept on the customer's account: KES 0.00");
  await expectNoHorizontalScroll(page);

  // The invoice now owes the rest.
  await main(page).getByRole("link", { name: "INV-00001" }).click();
  await expect(main(page)).toContainText("Still due KES 644.80");
  await expect(main(page).getByRole("region", { name: "Credit notes" })).toContainText("CN-00001");
});

test("sending a credit note back needs a comment", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/finance/credit-notes?status=awaiting_approval");
  await expect(heading(page, "Credit notes")).toBeVisible({ timeout: 15_000 });
  await main(page).getByRole("link", { name: "Draft" }).click();
  await main(page).getByRole("button", { name: "Send back" }).click();
  const dialog = page.getByRole("dialog", { name: /Send back/ });
  await expect(dialog.getByRole("button", { name: "Send back" })).toBeDisabled();
  await dialog.getByLabel("Why").fill("Attach the driver's photo");
  await dialog.getByRole("button", { name: "Send back" }).click();
  await expect(dialog).toBeHidden();
  await expect(main(page)).toContainText("Sent back by Grace Wanjiku: “Attach the driver's photo”");
  // The director didn't raise it: no edit, no submit.
  await expect(main(page).getByRole("button", { name: "Edit" })).toHaveCount(0);
});

test("a supervisor raises damage on their site's invoice, never a price correction", async ({
  page,
}) => {
  await signInAs(page, "Samuel Mutua", "/finance/credit-notes");
  await expect(heading(page, "Credit notes")).toBeVisible({ timeout: 15_000 });
  await expect(
    page
      .getByRole("navigation", { name: "Finance sections" })
      .getByRole("link", { name: "Credit notes" }),
  ).toBeVisible();
  // Their site's note, raised by finance: listed, not theirs to decide.
  await expect(main(page).getByTestId("credit-row")).toHaveCount(1);

  await main(page).getByRole("link", { name: "New credit note" }).click();
  await expect(heading(page, "New credit note")).toBeVisible();
  await main(page)
    .getByRole("button", { name: /Neema Mini Mart/ })
    .click();
  await expect(main(page).getByRole("radio", { name: "Damaged goods" })).toBeChecked();
  await expect(main(page).getByRole("radio", { name: "Price correction" })).toHaveCount(0);
  await main(page).getByLabel("What happened").fill("Two boxes wet on arrival");
  await main(page)
    .getByLabel(/Paracetamol 500 mg/)
    .fill("5");
  await main(page).getByRole("button", { name: "Save draft" }).click();
  await expect(main(page).getByText("At most 4 were invoiced.")).toBeVisible();
  await main(page)
    .getByLabel(/Paracetamol 500 mg/)
    .fill("2");
  await main(page).getByRole("button", { name: "Save draft" }).click();

  await expect(heading(page, /Draft credit note/)).toBeVisible();
  await expect(main(page).getByTestId("credit-total")).toHaveText("220.40");
  await main(page).getByRole("button", { name: "Submit for approval" }).click();
  const dialog = page.getByRole("dialog", { name: /Submit for approval/ });
  await dialog.getByRole("button", { name: "Submit for approval" }).click();
  await expect(dialog).toBeHidden();
  await expect(main(page)).toContainText("Awaiting approval");
  await expect(main(page)).toContainText("You raised this: a director approves it.");
  await expect(main(page).getByRole("button", { name: "Approve and post" })).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});
