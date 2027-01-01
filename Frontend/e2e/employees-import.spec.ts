import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Employee import (plan four_imports_plan, section 5), in mock mode. Everyone in the file is
// made up.

const FILE = [
  "Full name,Email,Phone,Department,Job title,Branch,Role in the system,Joining the January training?",
  "Synthetic Clerk,clerk@example.test,0700 000 401,Sales,Clerk,Nairobi HQ,Sales clerk,Yes",
  "Synthetic Director,director@example.test,,Management,Director,All branches,Director,No",
  "Synthetic Lost,lost@example.test,,,,Atlantis,Sales clerk,Yes",
  "",
].join("\n");

test("an employee list is checked, wide access confirmed, and people invited", async ({ page }) => {
  await signInAs(page, "Neema Wambui", "/m/user-admin");
  await page.getByRole("link", { name: "Import employees" }).click();
  await page
    .getByLabel("Employee list file")
    .setInputFiles({ name: "people.csv", mimeType: "text/csv", buffer: Buffer.from(FILE) });
  await page.getByRole("button", { name: "Check file" }).click();
  await expect(page).toHaveURL(/run=/);
  await expectNoHorizontalScroll(page);
  await expect(page.getByRole("button", { name: "Invite 1 person" })).toBeVisible();
  await page.getByLabel("This is right: invite").check();
  await page.getByRole("button", { name: "Invite 2 people" }).click();
  await expect(page.getByText("2 people invited, 1 row left out.")).toBeVisible();
  await expectNoHorizontalScroll(page);
});
