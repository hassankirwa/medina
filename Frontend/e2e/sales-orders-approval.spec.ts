import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Sales order approval, detail and backorders (designs O4, O5, O5p, O6, S2b; plan
// `sales-orders` step 3.2), in mock mode. Seeded: SO-00039 (Coast Care Pharmacy, Nairobi HQ,
// by Amina Yusuf) waits for approval of 2 boxes of paracetamol at 300.00 against the
// list's 320.00; SO-00038 (Coast Care, Nairobi HQ) is confirmed with 2 boxes of metronidazole
// waiting (none free: all expired) and 1 box of paracetamol waiting (stock has arrived);
// SO-00040 is a draft at Mombasa. Daniel Ouma heads Nairobi HQ. Every sign-in reloads the page
// and so the mock data: each test signs in once.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");

test("the head of branch approves a price override from My Tasks, then works the backorders", async ({
  page,
  isMobile,
}) => {
  await signInAs(page, "Daniel Ouma", "/tasks");
  await expect(page.getByRole("heading", { level: 1, name: /My Tasks/ })).toBeVisible({
    timeout: 15_000,
  });
  const row = main(page)
    .getByTestId(isMobile ? "task-card" : "task-row")
    .filter({ hasText: "SO-00039" });
  await expect(row).toContainText("Sales order exception", { timeout: 15_000 });
  await row.getByRole("link").first().click();

  // O5: why, with the list price, the requested one and the requester's reason.
  await expect(page).toHaveURL(/\/sales\/orders\/[0-9a-f-]+\/approval$/);
  await expect(page.getByRole("heading", { level: 1, name: "Approve SO-00039" })).toBeVisible({
    timeout: 15_000,
  });
  const why = main(page).getByTestId("approval-exception");
  await expect(why).toContainText("Price override");
  await expect(why).toContainText("List 320.00 → requested 300.00 (−6.25%)");
  await expect(why).toContainText("below branch minimum");
  await expect(why).toContainText("Matching a Nyali competitor's price");
  // 600.00 and its VAT.
  await expect(main(page).getByText("KES 696.00").first()).toBeVisible();
  await expectNoHorizontalScroll(page);

  // Rejecting needs a comment; approving a price doesn't.
  await page.getByRole("button", { name: "Reject" }).click();
  await expect(page.getByText("Say why: the requester reads it.")).toBeVisible();
  await page.getByLabel("Comment").fill("OK: a weekly buyer.");
  await page.getByRole("button", { name: "Approve", exact: true }).click();

  // O4: confirmed, with the decision in the activity and the batches held.
  await expect(page).toHaveURL(/\/sales\/orders\/[0-9a-f-]+$/);
  await expect(page.getByRole("heading", { level: 1, name: "SO-00039" })).toBeVisible();
  await expect(main(page).getByText("Confirmed").first()).toBeVisible();
  await expect(page.getByTestId("activity")).toContainText(
    "Price override approved by Daniel Ouma",
  );
  await expect(page.getByTestId("activity")).toContainText("OK: a weekly buyer.");
  await main(page).getByRole("button", { name: "View order" }).click();
  await expect(main(page).getByTestId("detail-line")).toContainText("SYN-PA-");
  await expect(main(page).getByText("Approved by", { exact: true })).toBeVisible();

  // O6: one line can be allocated now, the other still waits.
  await page
    .getByRole("navigation", { name: "Sales sections" })
    .getByRole("link", { name: "Backorders" })
    .click();
  await expect(page.getByRole("heading", { level: 1, name: "Backorders" })).toBeVisible({
    timeout: 15_000,
  });
  const lines = main(page).getByTestId("backorder");
  await expect(lines).toHaveCount(2);
  const metro = lines.filter({ hasText: "Metronidazole" });
  const para = lines.filter({ hasText: "Paracetamol" });
  await expect(metro).toContainText("Not yet");
  await expect(metro.getByRole("button", { name: /^Allocate now/ })).toBeDisabled();
  await expect(para).toContainText("free now");

  await page.getByLabel("Stock arrived").check();
  await expect(page).toHaveURL(/arrived=true/);
  await expect(lines).toHaveCount(1);
  await page.getByLabel("Stock arrived").uncheck();

  await para.getByRole("button", { name: /^Allocate now/ }).click();
  await expect(main(page).getByRole("status")).toContainText(
    /^SO-00038: 1 box Paracetamol.* reserved\.$/,
  );
  await expect(lines).toHaveCount(1);

  await metro.getByRole("button", { name: /^Cancel the wait/ }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Cancel the line" }).click();
  await expect(dialog.getByText("Say why.")).toBeVisible();
  await dialog.getByLabel("Reason").fill("Customer bought elsewhere.");
  await dialog.getByRole("button", { name: "Cancel the line" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(main(page).getByText("Nothing is waiting.")).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("the maker can't approve their own order, but can cancel it with a reason", async ({
  page,
}) => {
  await signInAs(page, "Amina Yusuf", "/sales/orders?status=awaiting_approval");
  await page.getByRole("radio", { name: /Nairobi HQ/ }).click();
  // "Awaiting approval" is a status filter on Sales orders (no longer a tab of its own).
  await expect(page.getByRole("heading", { level: 1, name: "Sales orders" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByRole("combobox", { name: "Status" })).toHaveValue("awaiting_approval");
  await main(page).getByRole("link", { name: "SO-00039" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "SO-00039" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByRole("button", { name: "Extend reservation" })).toBeVisible();
  await expectNoHorizontalScroll(page);
  await main(page).getByRole("link", { name: "Approval" }).click();
  await expect(page.getByText("You created this. Another approver must decide.")).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByRole("button", { name: "Approve", exact: true })).toBeDisabled();
  await expectNoHorizontalScroll(page);

  // Amina cancels her own order instead, with a reason.
  await page.getByRole("link", { name: "SO-00039" }).first().click();
  await page.getByRole("button", { name: "Cancel order…" }).click();
  await page.getByRole("dialog").getByLabel("Reason").fill("Customer changed their mind.");
  await page.getByRole("dialog").getByRole("button", { name: "Cancel the order" }).click();
  await expect(main(page).getByText("Cancelled").first()).toBeVisible();
  await expect(page.getByTestId("activity")).toContainText("Customer changed their mind.");
});

test("a draft prints as a quotation and is shared on WhatsApp; the customer page lists orders", async ({
  page,
}) => {
  await signInAs(page, "Amina Yusuf", "/sales/orders?status=draft");
  await page.getByRole("radio", { name: /Mombasa/ }).click();
  await main(page).getByRole("link", { name: "SO-00040" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "SO-00040" })).toBeVisible({
    timeout: 15_000,
  });
  const share = main(page).getByRole("link", { name: "Share on WhatsApp" });
  await expect(share).toHaveAttribute("href", /^https:\/\/wa\.me\/\?text=Quotation%20SO-00040/);

  await main(page).getByRole("link", { name: "Download order summary" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Quotation" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByTestId("print-vat")).toHaveText("KES 92.80");
  await expect(page.getByTestId("print-total")).toHaveText("KES 672.80");
  await expect(page.getByText("Prices are today's")).toBeVisible();
  await page.getByRole("link", { name: "Back to SO-00040" }).click();

  // S2b: the customer's Orders tab, and a new order started from the customer.
  await main(page).getByRole("link", { name: "Coast Care Pharmacy" }).click();
  await page.getByRole("link", { name: "Orders", exact: true }).click();
  await expect(page).toHaveURL(/tab=orders/);
  const orders = main(page).getByTestId("customer-order");
  await expect(orders.filter({ hasText: "SO-00040" })).toBeVisible({ timeout: 15_000 });
  await expect(orders.filter({ hasText: "SO-00039" })).toContainText("Awaiting approval");
  await main(page).getByRole("link", { name: "New order" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "New order" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(main(page)).toContainText("Coast Care Pharmacy");
});

test("a rejection with a comment sends the order back to draft and frees its stock", async ({
  page,
}) => {
  await signInAs(page, "Daniel Ouma", "/sales/orders?status=awaiting_approval");
  await main(page).getByRole("link", { name: "SO-00039" }).click();
  await main(page).getByRole("link", { name: "Approval" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Approve SO-00039" })).toBeVisible({
    timeout: 15_000,
  });
  await page.getByLabel("Comment").fill("Below our minimum: quote the list price.");
  await page.getByRole("button", { name: "Reject" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "SO-00039" })).toBeVisible();
  await expect(main(page).getByText("Draft").first()).toBeVisible();
  await expect(page.getByTestId("activity")).toContainText(
    "Price override rejected by Daniel Ouma",
  );
  await main(page).getByRole("button", { name: "View order" }).click();
  await expect(main(page).getByTestId("detail-line")).not.toContainText("SYN-PA-");
});
