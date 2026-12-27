import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Refunds (plan `finance-revision` F6), in mock mode. Seeded: one refund asked for by a clerk,
// one prepared by finance, one sent and not yet on the statement. Every value is made up.

const UHURU = "Uhuru Clinic · CUS-00087";

test("finance prepares a refund and can't approve it", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/refunds");
  const main = page.getByRole("main");
  await expect(main.getByRole("heading", { level: 1, name: "Refunds" })).toBeVisible();
  await expect(main.getByTestId("refund")).toHaveCount(2);
  await expectNoHorizontalScroll(page);
  await main.getByRole("link", { name: "RFD-2026-00001" }).click();
  await expect(main.getByRole("heading", { name: "Prepare it" })).toBeVisible();
  await expectNoHorizontalScroll(page);
  await main.getByRole("button", { name: "Send to the director" }).click();
  await expect(main.getByText("Waiting for the director to approve it.")).toBeVisible();
  await expect(main.getByRole("button", { name: "Approve", exact: true })).toHaveCount(0);
});

test("the director approves what finance prepared", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/finance/refunds");
  const main = page.getByRole("main");
  await main.getByRole("link", { name: "RFD-2026-00002" }).click();
  await main.getByRole("button", { name: "Approve", exact: true }).click();
  await expect(main.getByText("Waiting for finance to send it.")).toBeVisible();
});

test("finance confirms the statement line of a sent refund", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/refunds?show=paid");
  const main = page.getByRole("main");
  await main.getByRole("link", { name: "RFD-2026-00003" }).click();
  await main.getByRole("button", { name: "Confirm SYNOUT001" }).click();
  await expect(main.getByTestId("refund-line")).toContainText("SYNOUT001");
});

test("asking shows what the customer owes first, and needs a reason to refund", async ({
  page,
}) => {
  await signInAs(page, "Daniel Ouma", "/finance/refunds/new");
  const main = page.getByRole("main");
  await main.getByRole("searchbox", { name: "Find the customer" }).fill("Uhuru");
  await main
    .getByRole("combobox", { name: "Customer", exact: true })
    .selectOption({ label: UHURU });
  await expect(main.getByRole("alert", { name: "Unpaid invoices" })).toContainText(
    "This customer still owes KES 1,200.00",
  );
  await expectNoHorizontalScroll(page);
  await main.getByLabel("Amount to refund, KES").fill("500");
  await main.getByLabel("Why is it refunded?").fill("Order cancelled");
  await main.getByLabel("Why not use it on the unpaid invoices?").fill("Disputed invoice");
  await main.getByRole("button", { name: "Ask for the refund" }).click();
  // Paid in cash and small, but whoever asked never approves it.
  await expect(main.getByText(/someone else has to approve it/)).toBeVisible();
  await expect(main.getByRole("button", { name: "Approve", exact: true })).toHaveCount(0);
});
