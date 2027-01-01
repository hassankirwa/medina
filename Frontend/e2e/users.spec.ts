import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// User Administration → Users, in mock mode. Everyone is made up.

test("an administrator sees who was emailed, and sends a link again", async ({ page }) => {
  await signInAs(page, "Neema Wambui", "/users");
  await expect(page.getByRole("heading", { level: 1, name: "Users" })).toBeVisible();
  await expect(page.getByText(/^Invitation not sent/)).toBeVisible();
  await expectNoHorizontalScroll(page);

  await page.getByRole("button", { name: "Resend invitation: Synthetic Bounced" }).click();
  const dialog = page.getByRole("dialog", { name: "Resend invitation?" });
  await expect(dialog).toContainText("bounced@example.test");
  await dialog.getByRole("button", { name: "Send the email" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText(/^Invitation not sent/)).toBeHidden();

  await page.getByRole("button", { name: "Reset password: Amina Yusuf" }).click();
  await expect(page.getByRole("dialog", { name: "Reset password?" })).toContainText(
    "You never see it",
  );
  await expectNoHorizontalScroll(page);
});
