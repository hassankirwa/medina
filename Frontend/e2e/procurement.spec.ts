import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

test("the Procurement tile opens purchase orders, with coming-later tabs labelled", async ({
  page,
}) => {
  await signInAs(page, "Brian Kiptoo");
  await page.getByRole("link", { name: "Procurement" }).click();
  await expect(page).toHaveURL(/\/procurement$/);
  await expect(page.getByRole("heading", { name: "Purchase orders", level: 1 })).toBeVisible();
  const nav = page.getByRole("navigation", { name: "Procurement" });
  await expect(nav.getByText("Planning")).toBeVisible();
  await expect(nav.getByRole("link", { name: /Planning/ })).toHaveCount(0);
  await expectNoHorizontalScroll(page);

  await page.getByRole("link", { name: /PO-00003/ }).click();
  await expect(page.getByRole("table", { name: "Order items" })).toContainText("Amoxicillin");
  await expectNoHorizontalScroll(page);
});

test("a new order is delivered to the main warehouse only", async ({ page }) => {
  await signInAs(page, "Brian Kiptoo", "/procurement/orders/new");
  await expect(page.getByRole("heading", { name: "New purchase order", level: 1 })).toBeVisible();
  const form = page.locator("form");
  await expect(form.getByText("Deliver to")).toBeVisible();
  await expect(form.getByText("Nairobi HQ", { exact: true })).toBeVisible();
  await expect(page.getByRole("combobox", { name: "Deliver to" })).toHaveCount(0);
  await expect(page.getByText(/branches are supplied by transfer/)).toBeVisible();
});

test("an order item is found by typing", async ({ page }) => {
  await signInAs(page, "Brian Kiptoo", "/procurement/orders/new");
  await page.getByLabel("Supplier").selectOption({ label: "Synthetic Supplies Ltd (SUP-SYN1)" });
  const item = page.getByRole("combobox", { name: "Item 1" });
  await item.fill("zzz");
  await expect(page.getByText("No supplier you can order from sells “zzz”.")).toBeVisible();
  await item.fill("amox");
  await expect(page.getByRole("option", { name: /Amoxicillin/ })).toBeInViewport();
  await expectNoHorizontalScroll(page);
  await item.press("Enter");
  await expect(item).toHaveValue(/Amoxicillin/);
  await page.getByLabel(/^Quantity/).fill("8");
  await page.getByRole("button", { name: "Save draft" }).click();
  await expect(page.getByRole("heading", { name: "PO-00005", level: 1 })).toBeVisible();
});

test("an item another supplier sells switches the order to them", async ({ page }) => {
  await signInAs(page, "Brian Kiptoo", "/procurement/orders/new");
  const supplier = page.getByLabel("Supplier", { exact: true });
  await supplier.selectOption({ label: "Synthetic Supplies Ltd (SUP-SYN1)" });
  await page.getByRole("combobox", { name: "Item 1" }).fill("cetirizine");
  const offer = page.getByRole("option", { name: /Other Medical.*Switch supplier/ });
  await expect(offer).toBeInViewport();
  await expectNoHorizontalScroll(page);
  await offer.click();
  await expect(page.getByText("Supplier changed to Other Medical (synthetic).")).toBeVisible();
  await expect(supplier.locator("option:checked")).toHaveText(/Other Medical/);
  await expect(page.getByRole("combobox", { name: "Item 1" })).toHaveValue(/Cetirizine/);
});

test("a clerk receives an order into quarantine", async ({ page }) => {
  await signInAs(page, "Peter Mwangi", "/procurement/receipts");
  const expected = page.getByRole("list", { name: "Orders to receive" });
  await expected
    .getByRole("listitem")
    .filter({ hasText: "PO-00003" })
    .getByRole("link", { name: "Receive" })
    .click();
  await expect(page.getByRole("heading", { name: "Receive PO-00003", level: 1 })).toBeVisible();
  await expectNoHorizontalScroll(page);

  await page.getByLabel("Delivery note or invoice number").fill("DN-E2E-1");
  await page.getByLabel(/^Received \(/).fill("12");
  await page.getByLabel("Lot number").fill("SYN-LOT-E2E");
  await page.getByLabel("Expiry month").selectOption("09");
  await page.getByLabel("Expiry year").selectOption("2028");
  await page.getByRole("button", { name: "Review" }).click();
  await expect(page.getByRole("table", { name: "What arrived" })).toContainText("SYN-LOT-E2E");
  await page.getByRole("button", { name: "Continue" }).click();
  await page.getByRole("button", { name: "Post to quarantine" }).click();
  await expect(page.getByRole("heading", { name: "GRN-00002", level: 1 })).toBeVisible();
  await expect(page.getByText(/base units are in quarantine/)).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("a verifier releases a quarantined batch", async ({ page }) => {
  // The mock resets on each page load, so this uses the seeded posted receipt.
  await signInAs(page, "Ruth Njeri", "/procurement/quarantine");
  const receipt = page.getByRole("region", { name: "GRN-00001" });
  await receipt.getByRole("button", { name: "Release all" }).click();
  await expect(receipt).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});

/** The director approves PO-00002 (seeded awaiting approval) and stays on its page. */
async function approveOrder(page: Page) {
  await signInAs(page, "Grace Wanjiku", "/procurement");
  await page.getByRole("link", { name: /PO-00002/ }).click();
  await expect(page.getByRole("heading", { name: "PO-00002", level: 1 })).toBeVisible();
  await page.getByRole("button", { name: "Approve" }).click();
  await expect(page.getByRole("link", { name: "View document" })).toBeVisible();
}

test("an approved order's document shows the supplier, where to deliver and the total", async ({
  page,
}) => {
  await approveOrder(page);
  await page.getByRole("link", { name: "View document" }).click();
  await expect(page).toHaveURL(/\/procurement\/orders\/[^/]+\/document$/);
  await expect(page.getByRole("heading", { name: "PURCHASE ORDER", level: 1 })).toBeVisible();
  await expect(page.getByTestId("po-number")).toHaveText("PO-00002");
  await expect(page.getByTestId("po-supplier")).toContainText("Synthetic Supplies Ltd");
  await expect(page.getByTestId("po-deliver-to")).toContainText("Nairobi HQ");
  await expect(page.getByTestId("po-total")).toHaveText("KES 12,500.00");
  await expect(page.getByRole("table", { name: "Order lines" })).toContainText("SS-AMX-500");
  await expectNoHorizontalScroll(page);
});

test("an approved order downloads as PO-<number>.pdf", async ({ page }) => {
  await approveOrder(page);
  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Download PDF" }).click();
  expect((await download).suggestedFilename()).toBe("PO-00002.pdf");
});

test("WhatsApp opens a wa.me chat with the supplier's contact", async ({ page }) => {
  await approveOrder(page);
  const whatsapp = page.getByRole("link", { name: "WhatsApp" });
  await expect(whatsapp).toHaveAttribute("href", /^https:\/\/wa\.me\/254700000000\?text=/);
  await expect(whatsapp).toHaveAttribute("href", /PO-00002/);
  await expect(page.getByText("Download the PDF and attach it in WhatsApp")).toBeVisible();
  // A director approves but does not send: no Email for them.
  await expect(page.getByRole("link", { name: "Email", exact: true })).toHaveCount(0);
});

/** Procurement opens the Email screen of PO-00003 (seeded issued: approved onward). */
async function openEmail(page: Page) {
  await signInAs(page, "Brian Kiptoo", "/procurement");
  await page.getByRole("link", { name: /PO-00003/ }).click();
  await expect(page.getByRole("heading", { name: "PO-00003", level: 1 })).toBeVisible();
  await page.getByRole("link", { name: "Email", exact: true }).click();
  await expect(page).toHaveURL(/\/procurement\/orders\/[^/]+\/email$/);
  await expect(
    page.getByRole("heading", { name: "Email purchase order PO-00003", level: 1 }),
  ).toBeVisible();
}

test("an order is emailed with its PDF and shows in the order's emails", async ({ page }) => {
  await openEmail(page);
  await expect(page.getByRole("list", { name: "To addresses" })).toContainText(
    "orders@synthetic-supplies.test",
  );
  await expect(page.getByLabel("Subject")).toHaveValue(/^Purchase order PO-00003 from /);
  await expect(page.getByRole("button", { name: /PO-00003\.pdf/ })).toBeVisible();
  const message = page.getByLabel("Message");
  await expect(message).toHaveValue(/^Dear Orders desk,/);
  await message.fill("Dear Orders desk,\n\nPlease deliver by Friday.\n\nBrian Kiptoo");
  await expectNoHorizontalScroll(page);
  await page.getByRole("button", { name: "Send", exact: true }).click();

  await expect(page).toHaveURL(/\/procurement\/orders\/[^/]+\?emailed=/);
  await expect(page.getByRole("status")).toContainText(
    "Email sent to orders@synthetic-supplies.test",
  );
  const emails = page.getByRole("list", { name: "Emails" });
  await expect(emails).toContainText("Purchase order PO-00003 from");
  await expect(emails).toContainText("To orders@synthetic-supplies.test");
  await expect(emails).toContainText("Sent");
});

test("a wrong address blocks sending until it is removed", async ({ page }) => {
  await openEmail(page);
  const send = page.getByRole("button", { name: "Send", exact: true });
  await expect(send).toBeEnabled();
  await page.getByLabel("Cc", { exact: true }).fill("not-an-address");
  await page.getByLabel("Cc", { exact: true }).press("Enter");
  await expect(page.getByText("Not an email address: not-an-address")).toBeVisible();
  await expect(send).toBeDisabled();
  await page.getByRole("button", { name: "Remove not-an-address" }).click();
  await expect(send).toBeEnabled();
});
