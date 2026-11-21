import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

test("an unsigned visitor is sent to sign-in and returned to the page they asked for", async ({
  page,
}) => {
  await signInAs(page, "Grace Wanjiku", "/m/inventory");
  await expect(page).toHaveURL(/\/m\/inventory$/);
  await expect(page.getByText("Not built yet")).toBeVisible();
});

test("a user with several branches chooses one first", async ({ page }) => {
  await signInAs(page, "Amina Yusuf");
  await expect(page.getByRole("heading", { name: /where are you working today/i })).toBeVisible();
  await expectNoHorizontalScroll(page);
  await page.getByRole("radio", { name: /Nairobi HQ/ }).click();
  await expect(page.getByRole("heading", { name: "Your workspace" })).toBeVisible();
});

test("signing out ends the session", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku");
  await page.getByRole("button", { name: /^Account:/ }).click();
  await page.getByRole("menuitem", { name: "Sign out" }).click();
  await expect(page.getByRole("heading", { name: "You've signed out" })).toBeVisible();
  await page.goto("/workspace");
  await expect(page).toHaveURL(/\/sign-in/);
});

test("an account without Medina access sees why", async ({ page }) => {
  await signInAs(page, "Outside User");
  await expect(page.getByRole("heading", { name: /isn't set up yet/ })).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("a suspended account sees why", async ({ page }) => {
  await signInAs(page, "Suspended User");
  await expect(page.getByRole("heading", { name: /suspended/ })).toBeVisible();
});

test("unknown addresses show not found", async ({ page }) => {
  await page.goto("/no-such-page");
  await expect(page.getByRole("heading", { name: "Page not found" })).toBeVisible();
});
