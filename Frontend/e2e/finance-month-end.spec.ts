import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Month end: close, journal export and manual adjustments (designs A1, A2, J3, X1f;
// plan `finance` phase 9), in mock mode. Seeded: November waits for the director (Joyce Otieno
// asked on 3 December); MA-2026-00001, a KES 120.60 write-off Joyce made, waits for approval;
// the M-Pesa paybill charge QK8B7UNK3Z is set aside. Every name and amount is made up.

const main = (page: Page) => page.getByRole("main");
const heading = (page: Page, name: string | RegExp) =>
  page.getByRole("heading", { level: 1, name });
const months = (page: Page) => page.getByRole("navigation", { name: "Months" });
const check = (page: Page, name: RegExp) => main(page).getByRole("listitem", { name });

async function openMonthEnd(page: Page, who: string) {
  await signInAs(page, who, "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Month end" })
    .click();
  await expect(heading(page, "Month-end close")).toBeVisible({ timeout: 15_000 });
}

test("the director closes November, then re-opens it with a reason", async ({ page }) => {
  await openMonthEnd(page, "Grace Wanjiku");
  await months(page)
    .getByRole("button", { name: /Nov 2026/ })
    .click();
  await expect(main(page)).toContainText("Joyce Otieno asked to close");
  await expect(check(page, /The month has ended: done/)).toBeVisible();
  await expect(check(page, /Stock valuation reviewed: for information/)).toBeVisible();

  // Sending back needs a comment.
  await main(page).getByRole("button", { name: "Send back" }).click();
  const back = page.getByRole("dialog", { name: /Send back: Nov 2026/ });
  await expect(back.getByRole("button", { name: "Send back" })).toBeDisabled();
  await back.getByRole("button", { name: "Cancel" }).click();

  await main(page).getByRole("button", { name: "Close the month" }).click();
  const close = page.getByRole("dialog", { name: /Close the month: Nov 2026/ });
  await expect(close).toContainText("Nothing will post into Nov 2026");
  await close.getByRole("button", { name: "Close the month" }).click();
  await expect(close).toBeHidden();
  await expect(months(page).getByRole("button", { name: /Nov 2026/ })).toContainText("Closed");
  await expect(main(page)).toContainText("Closed by Grace Wanjiku");

  await main(page).getByRole("button", { name: "Re-open" }).click();
  const reopen = page.getByRole("dialog", { name: /Re-open: Nov 2026/ });
  await reopen.getByLabel("Reason").fill("Late credit note from Coast Care");
  await reopen.getByRole("button", { name: "Re-open" }).click();
  await expect(reopen).toBeHidden();
  await expect(months(page).getByRole("button", { name: /Nov 2026/ })).toContainText("Open");
  await expect(main(page)).toContainText("Late credit note from Coast Care");
  await expectNoHorizontalScroll(page);
});

test("finance can't ask to close a month that hasn't ended", async ({ page }) => {
  await openMonthEnd(page, "Joyce Otieno");
  // This month, the first in the list.
  await months(page).getByRole("button").first().click();
  await expect(check(page, /The month has ended: blocks the close/)).toBeVisible();
  await expect(
    main(page).getByRole("button", { name: "Ask the director to close" }),
  ).toBeDisabled();
  // November waits for the director: finance has nothing to do on it.
  await months(page)
    .getByRole("button", { name: /Nov 2026/ })
    .click();
  await expect(main(page)).toContainText("Joyce Otieno asked to close");
  await expect(main(page).getByRole("button", { name: "Close the month" })).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});

test("finance sends a balanced adjustment for approval", async ({ page }) => {
  await openMonthEnd(page, "Joyce Otieno");
  await page
    .getByRole("navigation", { name: "Month end" })
    .getByRole("link", { name: "Adjustments" })
    .click();
  await expect(heading(page, "Manual adjustments")).toBeVisible();
  await expect(main(page)).toContainText("MA-2026-00001");
  await main(page).getByRole("link", { name: "New adjustment" }).click();
  await expect(heading(page, "New manual adjustment")).toBeVisible();

  const send = main(page).getByRole("button", { name: "Send for approval" });
  await main(page).getByLabel("Branch").selectOption({ label: "Mombasa branch" });
  await main(page).getByLabel("Description").fill("Reclass a counter receipt to the bank");
  await main(page).getByLabel("Account, line 1").selectOption({ label: "1020 Bank: KCB" });
  await main(page).getByLabel("Debit, line 1").fill("500");
  await main(page).getByLabel("Account, line 2").selectOption({ label: "1030-MSA Cash: Mombasa" });
  await main(page).getByLabel("Credit, line 2").fill("400");
  await expect(main(page).getByTestId("difference")).toHaveText("100.00");
  await expect(main(page)).toContainText("Not balanced: debits KES 500.00, credits KES 400.00");
  await expect(send).toBeDisabled();

  await main(page).getByLabel("Credit, line 2").fill("500.00");
  await expect(main(page).getByTestId("difference")).toHaveText("0.00");
  await expect(send).toBeEnabled();
  await send.click();

  await expect(heading(page, /MA-2026-00002/)).toBeVisible();
  await expect(heading(page, /MA-2026-00002/)).toContainText("Waiting for approval");
  await expect(main(page)).toContainText("You made this: another director approves it.");
  await expect(main(page).getByRole("button", { name: "Approve" })).toHaveCount(0);
  await main(page).getByRole("button", { name: "Cancel adjustment" }).click();
  const dialog = page.getByRole("dialog", { name: /Cancel adjustment/ });
  await dialog.getByRole("button", { name: "Cancel adjustment" }).click();
  await expect(heading(page, /MA-2026-00002/)).toContainText("Cancelled");
  await expectNoHorizontalScroll(page);
});

test("a set-aside M-Pesa charge starts an adjustment", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Payments", exact: true })
    .click();
  await page
    .getByRole("navigation", { name: "Payments" })
    .getByRole("link", { name: "M-Pesa matching" })
    .click();
  await main(page)
    .getByRole("group", { name: "Show lines" })
    .getByRole("button", { name: /Set aside/ })
    .click();
  await main(page).getByRole("link", { name: "Make an adjustment" }).click();
  await expect(heading(page, "New manual adjustment")).toBeVisible();
  await expect(main(page)).toContainText("From statement line QK8B7UNK3Z");
  await expect(main(page).getByLabel("Description")).toHaveValue(
    /QK8B7UNK3Z: Bank or M-Pesa charges/,
  );
  await expect(main(page).getByLabel("Debit, line 1")).toHaveValue("22.00");
  await expect(main(page).getByLabel("Credit, line 2")).toHaveValue("22.00");
  await expect(main(page).getByLabel("Account, line 2")).toHaveValue(/.+/);
  await expectNoHorizontalScroll(page);
});

test("the director approves an adjustment from My Tasks; finance posts it", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/tasks?type=manual_adjustment");
  await main(page)
    .getByRole("link", { name: /MA-2026-00001/ })
    .first()
    .click();
  await expect(heading(page, /MA-2026-00001/)).toBeVisible({ timeout: 15_000 });
  await expect(main(page)).toContainText("Write off a short payment Coast Care disputes");
  await expect(main(page)).toContainText("Coast Care Pharmacy");
  await main(page).getByRole("button", { name: "Approve" }).click();
  const dialog = page.getByRole("dialog", { name: /Approve: MA-2026-00001/ });
  await dialog.getByLabel("Comment (optional)").fill("Agreed with the branch");
  await dialog.getByRole("button", { name: "Approve" }).click();
  await expect(heading(page, /MA-2026-00001/)).toContainText("Approved, not posted");
  // The approver never posts.
  await expect(main(page).getByRole("button", { name: "Post" })).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});

test("finance exports November's summary journals", async ({ page }) => {
  await openMonthEnd(page, "Joyce Otieno");
  await page
    .getByRole("navigation", { name: "Month end" })
    .getByRole("link", { name: "Journal export" })
    .click();
  await expect(heading(page, "Journal export")).toBeVisible();
  await main(page)
    .getByLabel("Month", { exact: true })
    .selectOption({ label: "Nov 2026 · Waiting to close" });
  await expect(main(page)).toContainText("Not closed: a file now is a preview");
  await expect(main(page)).toContainText("SAL · Sales");
  await expect(main(page)).toContainText("Sales, standard-rated");

  const download = page.waitForEvent("download");
  await main(page).getByRole("button", { name: "Download CSV" }).click();
  expect((await download).suggestedFilename()).toBe("journals-2026-11.csv");
  const history = main(page).getByRole("region", { name: "Export history" });
  await expect(history).toContainText("Joyce Otieno");
  await expect(history).toContainText("Preview: month not closed");

  // A line opens its entries in Journals.
  await main(page)
    .getByRole("link", { name: /SAL 1100 Receivables control: open the entries/ })
    .click();
  await expect(heading(page, "Journal entries")).toBeVisible();
  await expect(page).toHaveURL(/period=2026-11/);
  await expectNoHorizontalScroll(page);
});

test("the auditor reads month end but takes no step", async ({ page }) => {
  await openMonthEnd(page, "Peter Kamau");
  await months(page)
    .getByRole("button", { name: /Nov 2026/ })
    .click();
  await expect(main(page)).toContainText("Joyce Otieno asked to close");
  await expect(main(page).getByRole("button", { name: "Close the month" })).toHaveCount(0);
  await page
    .getByRole("navigation", { name: "Month end" })
    .getByRole("link", { name: "Adjustments" })
    .click();
  await expect(main(page)).toContainText("MA-2026-00001");
  await expect(main(page).getByRole("link", { name: "New adjustment" })).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});
