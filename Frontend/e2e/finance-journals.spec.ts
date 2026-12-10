import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Finance → Journals (designs F0, J1, J2; plan `finance` phase 2), in mock mode. Seeded, newest
// first: JE-2026-00006 reverses the bounced Lakeview cheque JE-2026-00002 (whose match to the
// Lakeview invoice JE-2026-00003 was undone); JE-2026-00005 is a Mombasa cash payment matched
// to Coast Care's invoice JE-2026-00004; JE-2026-00001 and JE-2026-00007 (dated weeks back)
// are supplier bills; JE-2026-00008 to JE-2026-00013 (dated earlier) are the payments mock's
// opening invoices and payments. Every sign-in reloads the page and so the mock data: each
// test signs in once.

const main = (page: Page) => page.getByRole("main");
const entries = (page: Page) => main(page).getByRole("table", { name: /Journal entries/ });

test("finance filters entries, follows a reversal and reverses an entry", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance");
  await expect(page.getByRole("heading", { level: 1, name: "Finance overview" })).toBeVisible();
  await expect(main(page).getByRole("link", { name: "JE-2026-00006" })).toBeVisible();
  await page
    .getByRole("navigation", { name: "Finance sections" })
    .getByRole("link", { name: "Journals" })
    .click();

  await expect(page.getByRole("heading", { level: 1, name: "Journal entries" })).toBeVisible();
  const rows = entries(page).getByRole("row");
  await expect(rows).toHaveCount(14);
  await expect(rows.nth(1)).toContainText("JE-2026-00006");
  await expect(rows.nth(1)).toContainText("Reverses JE-2026-00002");
  await expect(entries(page)).toContainText("7,900.60");
  await expectNoHorizontalScroll(page);

  await page.getByLabel("Status").selectOption("reversed");
  await expect(rows).toHaveCount(2);
  await main(page).getByRole("link", { name: "JE-2026-00002" }).click();

  await expect(page.getByRole("heading", { level: 1, name: /JE-2026-00002/ })).toContainText(
    "Reversed",
  );
  await expect(main(page).getByText(/Reason: Bounced cheque/)).toBeVisible();
  const matches = main(page).getByRole("table", { name: "Matches for each line" });
  await expect(matches).toContainText("JE-2026-00003");
  await expect(matches).toContainText(/Unmatched .*Cheque bounced/);
  await expect(main(page).getByText("Already reversed: no further actions.")).toBeVisible();
  await expect(main(page).getByRole("button", { name: "Reverse…" })).toHaveCount(0);

  // Coast Care's invoice has a payment matched to it: reversing is refused.
  await page.goto("/finance/journals?q=coast");
  await main(page).getByRole("link", { name: "JE-2026-00004" }).click();
  await main(page).getByRole("button", { name: "Reverse…" }).click();
  const dialog = page.getByRole("dialog", { name: "Reverse JE-2026-00004" });
  await dialog.getByRole("button", { name: "Reverse entry" }).click();
  await expect(dialog.getByText("Say why the entry is reversed.")).toBeVisible();
  await dialog.getByLabel("Reason").fill("Wrong customer");
  await dialog.getByRole("button", { name: "Reverse entry" }).click();
  await expect(dialog.getByText(/Payments are matched to this entry/)).toBeVisible();
  await dialog.getByRole("button", { name: "Cancel" }).click();

  // The supplier bill has nothing matched: it reverses, and the reversal opens.
  await page.goto("/finance/journals?q=cosmos");
  await main(page).getByRole("link", { name: "JE-2026-00001" }).click();
  await main(page).getByRole("button", { name: "Reverse…" }).click();
  await page.getByRole("dialog").getByLabel("Reason").fill("Bill entered twice");
  await page.getByRole("dialog").getByRole("button", { name: "Reverse entry" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /JE-2026-00014/ })).toBeVisible();
  await expect(
    main(page)
      .getByText(/Reverses/)
      .first(),
  ).toBeVisible();
  await expect(main(page).getByRole("link", { name: "JE-2026-00001" }).first()).toBeVisible();
  await expect(main(page).getByText("Reason: Bill entered twice")).toBeVisible();
});

test("the auditor reads entries but cannot reverse them", async ({ page }) => {
  await signInAs(page, "Peter Kamau", "/finance/journals");
  await expect(page.getByRole("heading", { level: 1, name: "Journal entries" })).toBeVisible();
  await expect(main(page).getByText(/only finance can reverse them/)).toBeVisible();
  await main(page).getByRole("link", { name: "JE-2026-00001" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /JE-2026-00001/ })).toBeVisible();
  await expect(main(page).getByRole("table", { name: /Lines of/ })).toContainText("88,200.00");
  await expect(main(page).getByRole("button", { name: "Reverse…" })).toHaveCount(0);
});

test("those without finance access get no Finance module", async ({ page }) => {
  await signInAs(page, "Peter Mwangi");
  await expect(page.getByRole("list", { name: "Modules" })).toBeVisible();
  await expect(
    page.getByRole("list", { name: "Modules" }).getByRole("link", { name: "Finance" }),
  ).toHaveCount(0);
  await page.goto("/finance/journals");
  await expect(page.getByText("No access to Finance")).toBeVisible();
});

test("a head of branch reaches the counter but not the books", async ({ page }) => {
  // Heads of branch take payments at the till (finance.counter) but keep no books.
  await signInAs(page, "Mary Achieng", "/finance/journals");
  await expect(page.getByText("No access to Finance")).toBeVisible();
});
