import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Settings (designs A3, A4; plan `finance` phase 3), in mock mode. Seeded: an approved
// sample account mapping (version 1, approved by Grace Wanjiku); no tax codes approved. Every
// sign-in reloads the mock data, so each persona's side is its own test; the four-eyes refusal
// itself is proven against the API (Backend `finance_settings.rs`).

const main = (page: Page) => page.getByRole("main");

test("finance proposes tax codes and submits them for the director", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Settings" })
    .click();
  await expect(page.getByRole("heading", { level: 1, name: "Account mapping" })).toBeVisible();
  await expect(main(page).getByText(/Sample, to be confirmed by the accountant/)).toBeVisible();
  await expect(main(page).getByRole("button", { name: "Connect" })).toBeDisabled();

  await page
    .getByRole("navigation", { name: "Finance settings" })
    .getByRole("link", { name: "Tax codes" })
    .click();
  await expect(page.getByRole("heading", { level: 1, name: "Tax codes" })).toBeVisible();
  await expect(page.getByRole("region", { name: "In force" })).toContainText(
    "No tax settings approved yet",
  );
  await expect(page.getByRole("region", { name: "KRA eTIMS" })).toContainText("Not decided");

  const form = page.getByRole("region", { name: "Propose a change" });
  await form.getByLabel("Rate 1 (%)").nth(1).fill("16");
  await form.getByRole("textbox", { name: "Comment" }).fill("Sample rates for the accountant");
  await form.getByRole("button", { name: "Submit for approval" }).click();
  await expect(form.getByText("A zero-rated code's rate is 0.")).toBeVisible();
  await form.getByLabel("Rate 1 (%)").nth(1).fill("0");
  await form.getByLabel("KRA PIN").fill("p051234567x");
  await expectNoHorizontalScroll(page);
  await form.getByRole("button", { name: "Submit for approval" }).click();

  const pending = page.getByRole("region", { name: /Proposed change/ });
  await expect(pending).toContainText("Awaiting approval");
  await expect(pending).toContainText("P051234567X");
  await expect(pending.getByRole("button", { name: "Approve" })).toHaveCount(0);
  await expect(pending.getByRole("button", { name: "Withdraw" })).toBeVisible();
  await expect(page.getByRole("list", { name: "tax settings history" })).toContainText("S16 16%");
  await expectNoHorizontalScroll(page);
});

test("the director reads the mapping in force and proposes nothing", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/finance/settings");
  await expect(page.getByRole("heading", { level: 1, name: "Account mapping" })).toBeVisible();
  const inForce = page.getByRole("region", { name: "In force" });
  await expect(inForce).toContainText("1010-MPESA");
  await expect(inForce).toContainText("approved by Grace Wanjiku");
  await expect(page.getByRole("region", { name: "Propose a change" })).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});

test("finance drafts a package code change", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/settings/accounts");
  const form = page.getByRole("region", { name: "Propose a change" });
  await form.getByLabel(/^1300 · VAT input/).fill("1310 bad");
  await form.getByRole("textbox", { name: "Comment" }).fill("Input VAT code");
  await form.getByRole("button", { name: "Save as draft" }).click();
  await expect(form.getByText(/Letters, digits and \. _ - \//)).toBeVisible();
  await form.getByLabel(/^1300 · VAT input/).fill("1310");
  await form.getByRole("button", { name: "Save as draft" }).click();
  const pending = page.getByRole("region", { name: /Proposed change/ });
  await expect(pending).toContainText("Draft");
  await expect(pending).toContainText("1310");
});

test("the auditor reads the settings and changes nothing", async ({ page }) => {
  await signInAs(page, "Peter Kamau", "/finance/settings/accounts");
  await expect(page.getByRole("region", { name: "In force" })).toContainText("1010-MPESA");
  await expect(page.getByRole("region", { name: "Propose a change" })).toHaveCount(0);
});
