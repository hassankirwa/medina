import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Settings → Documents (plan purchase-order-documents E.3), in mock mode. Seeded: approved
// document details "Along ICD Road, opposite Hifadhi House, Nairobi, Kenya", brand colour #0b4fd1, watermark on, no logo.
// Finance (Joyce Otieno) proposes; the auditor (Peter Kamau) reads.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const heading = (page: Page, name: string | RegExp) =>
  page.getByRole("heading", { level: 1, name });
// The real logo the app shows (Playwright runs from Frontend/).
const LOGO = {
  name: "medina-logo.png",
  mimeType: "image/png",
  buffer: readFileSync("public/medina-logo.png"),
};

test("the old finance address opens Settings → Documents with a preview", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/settings/documents");
  await expect(page).toHaveURL(/\/settings\/documents$/);
  await expect(heading(page, "Documents")).toBeVisible({ timeout: 15_000 });
  const inForce = page.getByRole("region", { name: "In force" });
  await expect(inForce).toContainText("Along ICD Road, opposite Hifadhi House, Nairobi, Kenya");
  await expect(inForce).toContainText("Brand colour #0b4fd1 · watermark on");
  await expect(inForce.getByTestId("documents-preview")).toContainText("PURCHASE ORDER");
  await expectNoHorizontalScroll(page);
});

test("finance sees the brand colour, contrast and logo in the live preview", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/workspace");
  await page.getByRole("link", { name: "System Settings" }).click();
  await expect(page).toHaveURL(/\/settings\/documents$/);
  await expect(heading(page, "Documents")).toBeVisible({ timeout: 15_000 });

  const form = page.getByRole("region", { name: "Propose a change" });
  const preview = form.getByRole("article", { name: "Document preview" });
  await expect(preview).toHaveAttribute("style", /--doc-brand: #0b4fd1/);
  await expect(form.getByTestId("brand-contrast")).toContainText("white");

  // A light colour: dark text on the band, titles dark.
  const hex = form.getByRole("textbox", { name: "Brand colour", exact: true });
  await hex.fill("#ffd600");
  await expect(preview).toHaveAttribute("style", /--doc-brand: #ffd600/);
  await expect(form.getByTestId("brand-contrast")).toContainText("dark");
  await expect(form.getByTestId("brand-contrast")).toContainText("they print dark");
  await hex.fill("#12345");
  await expect(form.getByText("Give # and six hex digits, like #0b4fd1.")).toBeVisible();
  await hex.fill("#3957a6");

  // The logo shows on the band and as the watermark.
  await form.getByLabel("Logo (PNG or JPEG, up to 500 KB)").setInputFiles(LOGO);
  await expect(preview.locator("img")).toHaveCount(1);
  await expect(preview.getByTestId("doc-watermark")).toHaveCount(1);
  const watermark = form.getByRole("switch", { name: /Watermark/ });
  await expect(watermark).toBeChecked();
  await watermark.uncheck();
  await expect(preview.getByTestId("doc-watermark")).toHaveCount(0);
  await watermark.check();
  await expectNoHorizontalScroll(page);
  if (process.env.SETTINGS_SHOT) {
    await form.getByRole("textbox", { name: "Website" }).fill("medina.test");
    await page.evaluate(() => window.scrollTo(0, 0));
    await page.screenshot({ path: process.env.SETTINGS_SHOT, fullPage: true });
  }

  await form.getByRole("textbox", { name: "Comment" }).fill("Brand colour from the logo");
  await form.getByRole("button", { name: "Submit for approval" }).click();
  const pending = page.getByRole("region", { name: /Proposed change/ });
  await expect(pending).toContainText("Awaiting approval");
  await expect(pending).toContainText("Brand colour #3957a6 · watermark on");
});

test("the auditor reads the document settings and proposes nothing", async ({ page }) => {
  await signInAs(page, "Peter Kamau", "/settings/documents");
  await expect(heading(page, "Documents")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("region", { name: "In force" })).toContainText(
    "Along ICD Road, opposite Hifadhi House, Nairobi, Kenya",
  );
  await expect(page.getByRole("region", { name: "Propose a change" })).toHaveCount(0);
});
