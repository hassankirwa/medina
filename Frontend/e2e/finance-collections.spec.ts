import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Collections (plan `finance` phase 8.8; designs F11, F11p), in mock mode. Seeded worklist, worst
// first (overdue × oldest days): Jamii Dispensary 18,900.00 / 124 days (Joyce Otieno), Coast Care
// Pharmacy 11,400.00 / 18 with an open promise (Amina Yusuf), Lakeview Chemists 9,500.00 / 21
// with a broken promise of 5,000.00 (Amina Yusuf), Uhuru Clinic 3,200.00 / 8 (nobody). Every
// sign-in reloads the mock data: each test signs in once. On a phone the rows are cards.

const main = (page: Page) => page.getByRole("main");
const isoDay = (offset: number) => {
  const d = new Date(Date.now() + 3 * 3_600_000);
  d.setUTCDate(d.getUTCDate() + offset);
  return d.toISOString().slice(0, 10);
};

test("finance filters broken promises, records a promise, logs a call and adds a note", async ({
  page,
}) => {
  await signInAs(page, "Joyce Otieno", "/finance/collections");
  await expect(page.getByRole("heading", { level: 1, name: "Collections worklist" })).toBeVisible();
  await expect(main(page).getByText(/4 customers/)).toBeVisible();

  await main(page).getByLabel("Broken promises").check();
  await expect(page).toHaveURL(/broken=true/);
  await expect(main(page).getByText(/1 customer\b/)).toBeVisible();
  await expect(main(page).getByText("Promise broken").filter({ visible: true })).toHaveCount(1);
  await main(page).getByLabel("Broken promises").uncheck();
  await expect(main(page).getByText(/4 customers/)).toBeVisible();

  await page.getByRole("button", { name: "Record promise for Lakeview Chemists" }).click();
  const promise = page.getByRole("dialog", { name: /Record promise to pay/ });
  await expect(promise.getByText(/Replaces the open promise/)).toHaveCount(0);
  await promise.getByLabel("Amount (KES)").fill("9,500");
  await promise.getByLabel("By date").fill(isoDay(40));
  await promise.getByRole("button", { name: "Save promise" }).click();
  await expect(promise.getByText(/At most 30 days ahead/)).toBeVisible();
  await promise.getByLabel("By date").fill(isoDay(10));
  await promise.getByLabel("Note").fill("Bank transfer once the tender pays");
  await promise.getByRole("button", { name: "Save promise" }).click();
  await expect(promise).toHaveCount(0);
  await expect(main(page).getByText("Promise broken").filter({ visible: true })).toHaveCount(0);

  await page.getByRole("button", { name: "Log call with Lakeview Chemists" }).click();
  const call = page.getByRole("dialog", { name: /Log call/ });
  await call.getByRole("button", { name: "Log call" }).click();
  await expect(call.getByText("Choose what came of the call.")).toBeVisible();
  await call.getByLabel("Outcome").selectOption({ label: "No answer" });
  await call.getByLabel("Notes").fill("Rang twice; will try the shop line");
  await call.getByRole("button", { name: "Log call" }).click();
  await expect(call).toHaveCount(0);

  await main(page).getByRole("button", { name: "Lakeview Chemists", exact: true }).click();
  const drawer = page.getByRole("dialog", { name: "Lakeview Chemists" });
  const history = drawer.getByRole("list", { name: "Promise history" });
  await expect(history.getByRole("listitem")).toHaveCount(2);
  await expect(history.getByRole("listitem").first()).toContainText("Promise open");
  await expect(history.getByRole("listitem").nth(1)).toContainText("Promise broken");
  await drawer.getByLabel("Note", { exact: true }).fill("Spoke to the owner's son; promise noted");
  await drawer.getByRole("button", { name: "Add note" }).click();
  await expect(drawer.getByRole("list", { name: "Collection notes" })).toContainText(
    "Spoke to the owner's son",
  );
  await expectNoHorizontalScroll(page);
});

test("a telesales agent works their own collections", async ({ page }, testInfo) => {
  await signInAs(page, "Amina Yusuf", "/finance");
  await page.getByRole("radio", { name: /Nairobi HQ/ }).click();
  await expect(page).toHaveURL(/\/finance\/collections/);
  await expect(
    page
      .getByRole("navigation", { name: "Finance sections" })
      .getByRole("link", { name: "Collections" }),
  ).toBeVisible();
  // No finance reading: no statements, no ageing or write-offs.
  await expect(page.getByRole("link", { name: /Statement of/ })).toHaveCount(0);
  await expect(page.getByRole("navigation", { name: "Credit control" })).toHaveCount(0);

  await main(page)
    .getByLabel("Assigned", { exact: true })
    .selectOption({ label: "Amina Yusuf (me)" });
  await expect(page).toHaveURL(/assignee=me/);
  await expect(main(page).getByText(/2 customers/)).toBeVisible();
  await expect(main(page).getByText("Jamii Dispensary")).toHaveCount(0);
  await expectNoHorizontalScroll(page);

  if (testInfo.project.name === "phone") {
    // F11p: cards with the call and promise at hand.
    const cards = page.getByRole("list", { name: "Collections worklist" });
    await expect(cards.getByRole("listitem")).toHaveCount(2);
    await expect(
      cards.getByRole("button", { name: "Log call with Coast Care Pharmacy" }),
    ).toBeVisible();
    return;
  }
  await page.getByRole("button", { name: "Schedule callback for Coast Care Pharmacy" }).click();
  const dialog = page.getByRole("dialog", { name: "Schedule callback" });
  await dialog.getByLabel("Reason").fill("Confirm the transfer went through");
  await dialog.getByRole("button", { name: "Schedule" }).click();
  await expect(dialog).toHaveCount(0);

  // The assign menu lists every collector, not only those already on the list (G1).
  await expect(
    main(page).getByLabel("Assigned for Coast Care Pharmacy").locator("option", {
      hasText: "Joyce Otieno",
    }),
  ).toHaveCount(1);

  // Hand Coast Care to nobody: it leaves Amina's list.
  await main(page).getByLabel("Assigned for Coast Care Pharmacy").selectOption({ label: "Nobody" });
  await expect(main(page).getByText(/1 customer\b/)).toBeVisible();
});

test("the director reads the worklist and records nothing", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/finance/collections");
  await expect(page.getByRole("heading", { level: 1, name: "Collections worklist" })).toBeVisible();
  await expect(main(page).getByText(/4 customers/)).toBeVisible();
  await expect(page.getByRole("button", { name: /Record promise for/ })).toHaveCount(0);
  await expect(page.getByRole("link", { name: "Statement of Jamii Dispensary" })).toBeVisible();
  await page.getByRole("button", { name: "Jamii Dispensary", exact: true }).click();
  const drawer = page.getByRole("dialog", { name: "Jamii Dispensary" });
  await expect(drawer.getByRole("list", { name: "Collection notes" })).toContainText(
    "suggests a write-off",
  );
  await expect(drawer.getByRole("button", { name: "Add note" })).toHaveCount(0);
});
