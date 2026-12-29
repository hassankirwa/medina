import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// My Tasks (sales designs X1, X1p), in mock mode. Seeded and waiting: Coast Care's limit
// request CLR-00005 and the AG-0003 amendment (both by Joyce Otieno, finance), price change
// PCR-00004 (finance), transfer TR-00003 from Nairobi HQ (Mary Achieng), purchase order
// PO-00002 (Brian Kiptoo). Every sign-in reloads the page and so the mock data: each test
// signs in once and moves on by links.

// The screens load on first visit; give a busy machine room.
test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");
/** Table rows from tablet up, cards on a phone. */
const tasks = (page: Page, isMobile: boolean) =>
  main(page).getByTestId(isMobile ? "task-card" : "task-row");
const task = (page: Page, isMobile: boolean, text: string | RegExp) =>
  tasks(page, isMobile).filter({ hasText: text });

test("the director's inbox lists what waits across modules and opens it", async ({
  page,
  isMobile,
}) => {
  await signInAs(page, "Grace Wanjiku");
  const tile = page.getByRole("link", { name: /My Tasks\W+\d+ waiting/ });
  await expect(tile).toBeVisible({ timeout: 15_000 });
  await tile.click();
  await expect(page).toHaveURL(/\/tasks$/);
  await expect(page.getByRole("heading", { level: 1, name: /My Tasks/ })).toBeVisible({
    timeout: 15_000,
  });

  // The screen loads on first visit; a slow machine needs more than the default wait.
  await expect(task(page, isMobile, "CUS-00118 Coast Care Pharmacy")).toContainText(
    "KES 100,000.00 → 130,000.00",
    { timeout: 15_000 },
  );
  await expect(task(page, isMobile, "AG-0003 amendment")).toContainText("Joyce Otieno");
  await expect(task(page, isMobile, "PCR-00004")).toContainText("3 lines");
  await expect(task(page, isMobile, "TR-00003")).toContainText("Nairobi HQ → Mombasa branch");
  await expect(task(page, isMobile, "PO-00002")).toContainText("KES 12,500.00");
  // Nothing the director made: no disabled approve.
  await expect(main(page).getByText("You created this.")).toHaveCount(0);
  await expectNoHorizontalScroll(page);

  // Filters live in the URL.
  await page.getByRole("combobox", { name: "Type" }).selectOption("purchase_order");
  await expect(page).toHaveURL(/type=purchase_order/);
  await expect(tasks(page, isMobile)).toHaveCount(1);
  await page.getByRole("combobox", { name: "Type" }).selectOption("");
  await page.getByRole("combobox", { name: "Branch" }).selectOption({ label: "Nairobi HQ" });
  await expect(page).toHaveURL(/branch=/);
  await expect(task(page, isMobile, "TR-00003")).toBeVisible();
  await expect(task(page, isMobile, "CUS-00118")).toHaveCount(0);

  await main(page)
    .getByRole("link", { name: /TR-00003/ })
    .click();
  await expect(page).toHaveURL(/\/inventory\/transfers\/[0-9a-f-]+$/);
  await expect(page.getByRole("heading", { level: 1, name: /TR-00003/ })).toBeVisible({
    timeout: 15_000,
  });
});

test("finance sees its price changes marked as its own, and no purchase orders", async ({
  page,
  isMobile,
}) => {
  await signInAs(page, "Joyce Otieno", "/tasks");
  const own = task(page, isMobile, "PCR-00004");
  await expect(own).toContainText("You created this. Another approver must decide.", {
    timeout: 15_000,
  });
  await expect(own.getByRole("button", { name: "Approve" })).toBeDisabled();
  await expect(task(page, isMobile, "AG-0003 amendment")).toContainText("(you)");
  await expect(main(page).getByText(/PO-\d+/)).toHaveCount(0);
  await expect(main(page).getByText("CUS-00118")).toHaveCount(0);

  await page.getByRole("combobox", { name: "Type" }).selectOption("purchase_order");
  await expect(main(page).getByText("No tasks match these filters.")).toBeVisible();
  await page.getByRole("button", { name: "Clear filters" }).click();
  await own.getByRole("link", { name: "Open" }).click();
  await expect(page).toHaveURL(/\/products\/price-changes\/[0-9a-f-]+$/);
});

test("an approval moves the task to Done by me", async ({ page, isMobile }) => {
  await signInAs(page, "Grace Wanjiku", "/customers/credit/requests");
  await main(page).getByRole("link", { name: "CLR-00005" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /Coast Care Pharmacy/ })).toBeVisible();
  await page.getByLabel("Comment").fill("Approved for the coast season");
  await page.getByRole("button", { name: "Approve" }).click();
  await expect(main(page).getByText("Approved", { exact: true }).first()).toBeVisible();

  await page.getByRole("link", { name: "All modules" }).click();
  await page.getByRole("link", { name: /My Tasks/ }).click();
  await expect(task(page, isMobile, "PCR-00004")).toBeVisible({ timeout: 15_000 });
  await expect(task(page, isMobile, "CUS-00118")).toHaveCount(0);

  await page.getByRole("link", { name: "Done by me" }).click();
  await expect(page).toHaveURL(/view=done/);
  const done = task(page, isMobile, "CUS-00118 Coast Care Pharmacy");
  await expect(done).toContainText("Approved");
  await expect(tasks(page, isMobile).first()).toContainText("CUS-00118 Coast Care Pharmacy");
});

test("on a phone the tasks are cards", async ({ page, isMobile }) => {
  test.skip(!isMobile, "phone layout");
  await signInAs(page, "Grace Wanjiku", "/tasks");
  await expect(main(page).getByTestId("task-card").first()).toBeVisible({ timeout: 15_000 });
  await expect(main(page).getByRole("table")).toBeHidden();
  await expect(task(page, true, "PCR-00004")).toContainText("Joyce Otieno · Organization");
  await expectNoHorizontalScroll(page);
  await main(page)
    .getByRole("link", { name: /PO-00002/ })
    .click();
  await expect(page).toHaveURL(/\/procurement\/orders\/[0-9a-f-]+$/);
});

test("the warehouse operator sees the work waiting and opens it", async ({ page, isMobile }) => {
  await signInAs(page, "Peter Mwangi");
  const tile = page.getByRole("link", { name: /My Tasks\W+\d+ waiting/ });
  await expect(tile).toBeVisible({ timeout: 15_000 });
  await tile.click();
  await expect(page).toHaveURL(/\/tasks$/);
  await expect(tasks(page, isMobile).first()).toBeVisible({ timeout: 15_000 });
  // Work is done on its own screen: nothing to approve or reject here.
  await expect(main(page).getByRole("button", { name: "Approve" })).toHaveCount(0);
  await expect(main(page).getByText("You created this.")).toHaveCount(0);
  await expectNoHorizontalScroll(page);

  await page.getByRole("combobox", { name: "Type" }).selectOption("order_pick");
  await expect(page).toHaveURL(/type=order_pick/);
  const pick = tasks(page, isMobile).first();
  await expect(pick).toContainText(/SO-\d+/);
  await expect(pick).toContainText("Order to pick");
  await pick.getByRole("link", { name: /SO-\d+/ }).click();
  await expect(page).toHaveURL(/\/warehouse\?/);
  await expect(page.getByRole("heading", { level: 1, name: /Warehouse/ })).toBeVisible({
    timeout: 15_000,
  });
});
