import { expect, test, type Locator, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Credit control live (plan `finance` phase 8.7; designs F10b, CR2 redraw), in mock mode.
// Seeded: Lakeview Chemists CUS-00131 (Kisumu, limit 50,000.00) was held by the credit rules
// when its cheque RCP-2026-00003 bounced on 09 Dec; an earlier auto-hold (over limit) was
// released by Joyce Otieno. Its suggested limit is 40,000.00, one step lower for slow payment.
// The sample credit control settings are approved. Every sign-in reloads the mock data: each
// test signs in once.

const main = (page: Page) => page.getByRole("main");

async function chooseCustomer(scope: Locator, search: string, label: RegExp) {
  await scope.getByLabel("Find the customer").fill(search);
  const select = scope.getByLabel("Customer", { exact: true });
  await expect(select.locator("option", { hasText: label })).toHaveCount(1);
  await select.selectOption({
    label: (await select.locator("option", { hasText: label }).textContent())!,
  });
}

test("finance reads an auto-hold on the credit tab and releases it with a reason", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/customers");
  await main(page).getByRole("link", { name: "Lakeview Chemists", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Lakeview Chemists" })).toBeVisible();
  await expect(main(page).getByText("Auto-hold", { exact: true })).toBeVisible();
  await page.getByRole("link", { name: "Credit", exact: true }).click();

  await expect(page.getByRole("region", { name: "Auto-hold", exact: true })).toContainText(
    "RCP-2026-00003 (9,500.00) bounced",
  );
  await expect(page.getByRole("heading", { name: "Payment behaviour" })).toBeVisible();
  await expect(main(page).getByText("9 of 17 invoices")).toBeVisible();
  const rules = main(page).getByRole("table", { name: "Credit rules and what each finds now" });
  await expect(rules.getByRole("row", { name: /Cheque bounced/ })).toContainText("Fired");
  await expect(rules.getByRole("row", { name: /Used above the limit/ })).toContainText("Clear");
  await expect(page.getByTestId("suggested-limit")).toHaveText("KES 40,000.00");
  await expect(main(page).getByText(/Lowered one step/)).toBeVisible();

  // The suggestion prefills a limit request; the director still approves it.
  await page.getByRole("button", { name: "Request limit change" }).click();
  const dialog = page.getByRole("dialog", { name: "Request new credit limit" });
  await expect(dialog.getByLabel("New limit (KES)")).toHaveValue("40000.00");
  await expect(dialog.getByLabel("Reason (required)")).toHaveValue(/Suggested limit/);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  const history = page.getByRole("list", { name: "Hold history" });
  await expect(history.getByRole("listitem")).toHaveCount(3);
  await expect(history.getByRole("listitem").first()).toContainText("Credit rule");
  await expectNoHorizontalScroll(page);

  const release = page.getByRole("region", { name: "Release hold" });
  await release.getByRole("button", { name: "Release hold" }).click();
  await expect(release.getByText("Give a reason.")).toBeVisible();
  await release
    .getByLabel("Reason (required)")
    .fill("Customer paid 9,500.00 by bank transfer to replace the cheque");
  await release.getByRole("button", { name: "Release hold" }).click();
  await expect(history.getByRole("listitem")).toHaveCount(4);
  await expect(history.getByRole("listitem").first()).toContainText("On hold → Active");
  await expect(history.getByRole("listitem").first()).toContainText("Joyce Otieno");
  await expect(main(page).getByText("Auto-hold", { exact: true })).toHaveCount(0);
});

test("credit control opens a customer's credit profile from the ageing", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/finance/ageing");
  const nav = page.getByRole("navigation", { name: "Credit control" });
  await expect(nav.getByRole("link", { name: "Collections" })).toBeVisible();
  await expect(nav.getByRole("link", { name: "Write-offs" })).toBeVisible();
  await page.getByRole("link", { name: "Credit profile of Lakeview Chemists" }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: "Lakeview Chemists · credit" }),
  ).toBeVisible();
  await expect(page.getByRole("heading", { name: "Exposure" })).toBeVisible();
  await expect(page.getByTestId("suggested-limit")).toHaveText("KES 40,000.00");
  // The director has no hold rights at Kisumu here and asks for no limits.
  await expect(page.getByRole("region", { name: "Release hold" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Request limit change" })).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});

test("finance proposes credit control settings with an exempt customer", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/settings/credit-control");
  await expect(page.getByRole("heading", { level: 1, name: "Credit control" })).toBeVisible();
  const inForce = page.getByRole("region", { name: "In force" });
  await expect(inForce).toContainText("Any invoice more than 60 days overdue");
  await expect(inForce).toContainText("approved by Grace Wanjiku");

  const form = page.getByRole("region", { name: "Propose a change" });
  await form.getByLabel("Days overdue (more than)").fill("400");
  await form.getByLabel(RegExp("^" + "Promise to pay broken")).selectOption("hold");
  await chooseCustomer(form, "Coast", /Coast Care Pharmacy/);
  await form.getByRole("button", { name: "Add exemption" }).click();
  await expect(form.getByText("Say why this customer is exempt.")).toBeVisible();
  await form.getByLabel("Why exempt").fill("Government tender: pays in 90 days");
  await form.getByRole("button", { name: "Add exemption" }).click();
  await expect(form.getByRole("list", { name: "Exempt customers" })).toContainText(
    "Coast Care Pharmacy",
  );
  await form.getByRole("textbox", { name: "Comment" }).fill("Tighter overdue rule");
  await form.getByRole("button", { name: "Submit for approval" }).click();
  await expect(form.getByText("1 to 365 days.")).toBeVisible();
  await form.getByLabel("Days overdue (more than)").fill("45");
  await expectNoHorizontalScroll(page);
  await form.getByRole("button", { name: "Submit for approval" }).click();

  const pending = page.getByRole("region", { name: /Proposed change/ });
  await expect(pending).toContainText("Awaiting approval");
  await expect(pending).toContainText("Any invoice more than 45 days overdue");
  await expect(pending).toContainText("Government tender");
  await expect(pending.getByRole("button", { name: "Approve" })).toHaveCount(0);
});
