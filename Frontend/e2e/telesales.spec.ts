import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Telesales (designs U1–U3, T2–T4; plans `sales-orders` step 4.2 and `sales-module-unified`
// phase 2), in mock mode. Seeded for Amina Yusuf
// at Nairobi HQ: callbacks "Confirm Mtwapa delivery days" (Coast Care, overdue), "Price enquiry
// follow-up" (Uhuru Clinic, due now), "Account on hold · explain" (Lakeview, later today) and
// "Stock availability" (Uhuru, next week); calls CALL-00001 to CALL-00003. Every sign-in
// reloads the page and so the mock data: each test signs in once and then moves by links.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");
const COAST = "c2000000-0000-4000-8000-000000000118";

async function signIn(page: Page, path: string) {
  await signInAs(page, "Amina Yusuf", path);
  await page.getByRole("radio", { name: /Nairobi HQ/ }).click();
}

test("an agent starts a call from the desk, schedules a callback and ends the call", async ({
  page,
}) => {
  await signIn(page, "/telesales");
  await expect(page.getByRole("heading", { level: 1, name: "My call desk" })).toBeVisible({
    timeout: 15_000,
  });
  const today = main(page).getByRole("table", { name: /Your open callbacks/ });
  await expect(today.getByTestId("desk-callback").first()).toContainText("Coast Care Pharmacy");
  await expect(today).toContainText("Overdue");
  await expect(today).toContainText("Price enquiry follow-up");
  await expect(main(page).getByRole("list", { name: "Recent calls" })).toContainText(
    "Coast Care Pharmacy",
  );
  await expectNoHorizontalScroll(page);

  // Start an incoming call with Coast Care.
  await main(page).getByRole("button", { name: "Start a call" }).click();
  await page.getByRole("combobox", { name: "Customer" }).fill("Coast");
  await page.getByRole("option", { name: /Coast Care Pharmacy/ }).click();
  await page.getByLabel("Phone number (optional)").fill("0711 000 412");
  await page.getByRole("button", { name: "Start call" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /On call · Coast Care/ })).toBeVisible({
    timeout: 15_000,
  });
  await expect(main(page)).toContainText("CALL-00004");
  await expect(main(page)).toContainText("0711 000 412");
  await expectNoHorizontalScroll(page);

  // An order is taken on order entry under the call bar, with the way back to the call.
  await main(page).getByRole("link", { name: "New order in this call" }).click();
  const bar = page.getByRole("region", { name: "Call in progress" });
  await expect(bar).toContainText("CALL-00004");
  await expect(page.getByRole("heading", { level: 1, name: "New sales order" })).toBeVisible();
  await expect(page.getByTestId("entry-chip")).toHaveText("Phone · Incoming call");
  await bar.getByRole("link", { name: "CALL-00004" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /On call/ })).toBeVisible();

  // Schedule a callback from the call.
  await main(page).getByRole("button", { name: "Schedule callback" }).click();
  const dialog = page.getByRole("dialog", { name: "Schedule callback" });
  await dialog.getByLabel("Reason").fill("Send the December price list");
  await dialog.getByRole("button", { name: "Schedule" }).click();
  await expect(dialog).toBeHidden();
  await expect(main(page)).toContainText("Send the December price list");

  // End the call: an outcome is required.
  await page.getByRole("button", { name: "End call" }).click();
  const end = page.getByRole("dialog", { name: "End call" });
  await end.getByRole("button", { name: "End call" }).click();
  await expect(end).toContainText("Choose how the call ended.");
  await end.getByLabel("Outcome").selectOption("information");
  await end.getByLabel("Notes (optional)").fill("Asked about the delivery days");
  await end.getByRole("button", { name: "End call" }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: /Call ended · Coast Care/ }),
  ).toBeVisible();
  await expect(main(page)).toContainText("Enquiry only");
  await expect(main(page)).toContainText("Asked about the delivery days");

  // The call history lists it; filters live in the URL.
  await page
    .getByRole("navigation", { name: "Sales sections" })
    .getByRole("link", { name: "Call history" })
    .click();
  await expect(main(page).getByTestId("call-row").first()).toContainText("CALL-00004");
  await page.getByRole("combobox", { name: "Outcome" }).selectOption("no_answer");
  await expect(page).toHaveURL(/outcome=no_answer/);
  await expect(main(page).getByTestId("call-row")).toHaveCount(1);
  await expect(main(page).getByTestId("call-row")).toContainText("Lakeview");
  await expectNoHorizontalScroll(page);
});

test("an agent calls back a customer and completes the callback with the next one", async ({
  page,
}) => {
  await signIn(page, "/telesales");
  const row = main(page)
    .getByTestId("desk-callback")
    .filter({ hasText: "Price enquiry follow-up" });
  await row.getByRole("button", { name: /Call now/ }).click();

  // U3: the callback order opens under the call bar, with the callback's reason.
  await expect(page.getByRole("heading", { level: 1, name: "Callback order" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(main(page)).toContainText("Reason: Price enquiry follow-up");
  await expect(main(page)).toContainText("Callback completed when call outcome is saved.");
  const bar = page.getByRole("region", { name: "Call in progress" });
  await bar.getByRole("link", { name: /^CALL-/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: /On call · Uhuru Clinic/ })).toBeVisible(
    { timeout: 15_000 },
  );
  await expect(main(page)).toContainText("This call works on: Price enquiry follow-up");

  await main(page).getByRole("button", { name: "Complete callback" }).click();
  const dialog = page.getByRole("dialog", { name: "Complete callback" });
  await dialog.getByRole("button", { name: "Callback needed" }).click();
  await expect(dialog.getByRole("checkbox", { name: "Schedule next callback" })).toBeChecked();
  await dialog.getByLabel("Next Reason").fill("Confirm the order after their stock count");
  await dialog.getByRole("button", { name: "Save outcome" }).click();
  await expect(dialog).toBeHidden();
  await expect(main(page)).toContainText("Confirm the order after their stock count");

  // A second call can't start while this one is open.
  await page
    .getByRole("navigation", { name: "Sales sections" })
    .getByRole("link", { name: "My call desk" })
    .click();
  await expect(page.getByRole("status").filter({ hasText: /You are on CALL-/ })).toBeVisible({
    timeout: 15_000,
  });

  // The callbacks list: open ones, then completed (filter in the URL).
  await page
    .getByRole("navigation", { name: "Sales sections" })
    .getByRole("link", { name: "Callbacks", exact: true })
    .click();
  await expect(main(page).getByTestId("callback-item").first()).toBeVisible({ timeout: 15_000 });
  await expect(main(page)).toContainText("Confirm the order after their stock count");
  await page.getByRole("combobox", { name: "Which callbacks" }).selectOption("closed");
  await expect(page).toHaveURL(/state=closed/);
  await expect(main(page).getByTestId("callback-item")).toHaveCount(1);
  await expect(main(page).getByTestId("callback-item")).toContainText("Callback needed");
  await expectNoHorizontalScroll(page);
});

test("the customer's Calls tab lists calls and callbacks, and reschedules one", async ({
  page,
}) => {
  await signIn(page, `/customers/${COAST}?tab=calls`);
  await expect(main(page).getByRole("heading", { name: "Callbacks" })).toBeVisible({
    timeout: 15_000,
  });
  const item = main(page)
    .getByTestId("callback-item")
    .filter({ hasText: "Confirm Mtwapa delivery days" });
  await expect(item).toBeVisible();
  await expect(main(page).getByTestId("call-row")).toContainText(["CALL-00003"]);
  await expectNoHorizontalScroll(page);

  await item.getByRole("button", { name: "Reschedule" }).click();
  const dialog = page.getByRole("dialog", { name: "Reschedule callback" });
  const tomorrow = new Date(Date.now() + 86_400_000);
  const two = (n: number) => String(n).padStart(2, "0");
  await dialog
    .getByLabel("Date")
    .fill(`${tomorrow.getFullYear()}-${two(tomorrow.getMonth() + 1)}-${two(tomorrow.getDate())}`);
  await dialog.getByLabel("Time").fill("09:30");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
  await expect(item).toContainText("09:30");

  await item.getByRole("button", { name: "Cancel…" }).click();
  const cancel = page.getByRole("dialog", { name: "Cancel callback" });
  await cancel.getByLabel("Reason").fill("Customer will call us");
  await cancel.getByRole("button", { name: "Cancel callback" }).click();
  await expect(cancel).toBeHidden();
  await expect(item).toContainText("Cancelled");
});
