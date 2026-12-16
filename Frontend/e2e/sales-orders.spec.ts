import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Sales orders (designs O1, U4 order entry, O3; plan `sales-orders` step 3.1 and
// `sales-module-unified` phase 2), in mock mode. Seeded:
// SO-00036 cancelled and SO-00037 confirmed (Uhuru Clinic, Nairobi HQ); SO-00038 confirmed with
// 2 boxes of metronidazole backordered and SO-00039 waiting for approval of a hand-typed price
// (Coast Care Pharmacy, Nairobi HQ, by Amina Yusuf); SO-00040 a draft for Coast Care at
// Mombasa, 2 boxes of paracetamol. Mombasa holds 150 paracetamol tablets (1 box) free; its own
// list sells the wholesale box at 290.00. Coast Care: limit 100,000.00, balance 94,800.00.
// Every sign-in reloads the page and so the mock data: each test signs in once.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");
const orders = (page: Page, isMobile: boolean) =>
  main(page).getByTestId(isMobile ? "order-card" : "order-row");

/** "Find medicines": search, set the quantity on the row and add it to the order. */
async function addMedicine(page: Page, query: string, name: RegExp, qty: string) {
  await page.getByLabel("Search medicines").fill(query);
  const row = page.getByTestId("medicine-row").filter({ hasText: name }).first();
  await row.getByRole("textbox", { name: /^Quantity to add/ }).fill(qty);
  await row.getByRole("button", { name: /^Add / }).click();
}

test("an agent takes a WhatsApp order, sees what confirming will do, and sends it for approval", async ({
  page,
  isMobile,
}) => {
  await signInAs(page, "Amina Yusuf", "/sales/orders");
  await page.getByRole("radio", { name: /Mombasa/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Sales orders" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(orders(page, isMobile).filter({ hasText: "SO-00040" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(orders(page, isMobile).filter({ hasText: "SO-00039" })).toContainText(
    "Awaiting approval",
  );

  // Filters live in the URL.
  await page.getByRole("combobox", { name: "Status" }).selectOption("draft");
  await expect(page).toHaveURL(/status=draft/);
  await expect(orders(page, isMobile)).toHaveCount(1);
  await page.getByRole("combobox", { name: "Status" }).selectOption("");
  await expectNoHorizontalScroll(page);

  await main(page).getByRole("link", { name: "New order" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "New order" })).toBeVisible({
    timeout: 15_000,
  });
  await page.getByRole("button", { name: "Review order" }).click();
  await expect(page.getByText("Choose the customer.")).toBeVisible();

  // U4: a WhatsApp order typed in by hand.
  await page.getByRole("group", { name: "Channel" }).getByText("WhatsApp").click();
  await expect(page.getByRole("heading", { level: 1, name: "WhatsApp order" })).toBeVisible();
  await expect(page.getByTestId("entry-chip")).toHaveText("WhatsApp · Manual entry");
  await page.getByLabel("Message reference").fill("WA-02419");
  await page.getByRole("combobox", { name: "Customer" }).fill("Coast");
  await page.getByRole("option", { name: /Coast Care Pharmacy/ }).click();
  await page.getByLabel("Source warehouse").selectOption({ label: "Mombasa branch" });
  await addMedicine(page, "Paracetamol", /Paracetamol \(synthetic\)/, "3");
  await expect(page.getByTestId("order-line")).toHaveCount(1);

  // The chosen product's stock, in the order unit: Mombasa can sell one box now.
  await page
    .getByTestId("medicine-row")
    .filter({ hasText: /Paracetamol \(synthetic\)/ })
    .getByRole("radio")
    .check();
  await expect(page.getByTestId("selected-footer")).toContainText("Mombasa available: 1 box");
  await expect(page.getByTestId("stock-table")).toContainText("Mombasa branch");

  const entry = page.getByTestId("order-line");
  await entry.getByRole("button", { name: "Options" }).click();
  await entry.getByLabel("Type a price (needs approval)").check();
  await entry.getByLabel(/^Price for Paracetamol/).fill("280.00");
  await page.getByRole("button", { name: "Review order" }).click();
  await expect(page.getByText(/Say why this price/)).toBeVisible();
  await entry
    .getByLabel(/^Reason for the price of Paracetamol/)
    .fill("Matching a Nyali competitor; buys weekly.");
  await expect(page.getByTestId("entry-total")).toContainText("KES 840.00");
  await expectNoHorizontalScroll(page);
  await page.getByRole("button", { name: "Review order" }).click();

  // O3: the line check, credit and what will happen.
  await expect(page).toHaveURL(/\/sales\/orders\/[0-9a-f-]+\/review$/);
  await expect(
    page.getByRole("heading", { level: 1, name: "Review SO-00041 · Coast Care Pharmacy" }),
  ).toBeVisible({ timeout: 15_000 });
  const line = main(page).getByTestId("review-line");
  await expect(line).toContainText("KES 280.00");
  await expect(line).toContainText("Override");
  await expect(line).toContainText("Partly · 1 of 3");
  await expect(line).toContainText("2 box backordered");
  // VAT as the credit check and the invoice count it.
  await expect(page.getByTestId("review-vat")).toHaveText("KES 134.40");
  await expect(page.getByTestId("review-total")).toHaveText("KES 974.40");
  await expect(main(page).getByText("Within the limit")).toBeVisible();
  const happens = page.getByTestId("what-happens");
  await expect(happens).toContainText("Line 1 partly reserved (1 of 3 box); 2 box backordered.");
  await expect(happens).toContainText("Needs approval: price override");
  await expect(happens).toContainText("4 hours");
  await expectNoHorizontalScroll(page);

  await page.getByRole("button", { name: "Confirm & send for approval" }).click();
  await expect(page).toHaveURL(/\/sales\/orders\/[0-9a-f-]+$/);
  await expect(page.getByRole("heading", { level: 1, name: "SO-00041" })).toBeVisible();
  await expect(main(page).getByText("Awaiting approval").first()).toBeVisible();
  await expect(main(page).getByTestId("order-item")).toContainText("280.00");
  await main(page).getByRole("button", { name: "View order" }).click();
  await expect(main(page).getByTestId("detail-line")).toContainText("KES 280.00");
});

test("a draft is edited and confirmed; a stale edit and a customer on hold are stopped", async ({
  page,
}) => {
  await signInAs(page, "Amina Yusuf", "/sales/orders?status=draft");
  await page.getByRole("radio", { name: /Mombasa/ }).click();
  await main(page).getByRole("link", { name: "SO-00040" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "SO-00040" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(main(page)).toContainText("at today's prices");

  // Only 1 box is free at Mombasa: the review says the other one waits.
  await main(page).getByRole("link", { name: "Review & confirm" }).click();
  await expect(main(page).getByTestId("review-line")).toContainText("Partly · 1 of 2");
  await expect(main(page).getByTestId("review-line")).toContainText("Branch list");
  await main(page).getByRole("link", { name: "← Back to edit" }).click();
  await expect(page.getByTestId("order-code")).toHaveText("SO-00040");

  // Someone else saves the draft first: this edit is stale.
  await page.evaluate(async () => {
    const id = location.pathname.split("/")[3];
    const headers = { Authorization: "Bearer mock:agent", "Content-Type": "application/json" };
    const o = await (await fetch(`/api/v1/sales-orders/${id}`, { headers })).json();
    await fetch(`/api/v1/sales-orders/${id}`, {
      method: "PUT",
      headers: { ...headers, "Idempotency-Key": crypto.randomUUID() },
      body: JSON.stringify({
        channel: o.channel,
        customer_id: o.customer_id,
        site_id: o.site.id,
        fulfilment: o.fulfilment,
        delivery_label: o.delivery?.label ?? null,
        source_reference: o.source_reference,
        note: "Changed by a colleague",
        lines: o.lines.map((l: { sku_id: string; unit_code: string; quantity: number }) => ({
          sku_id: l.sku_id,
          unit_code: l.unit_code,
          quantity: l.quantity,
        })),
        expected_version: o.version,
      }),
    });
  });
  await page.getByLabel(/^Quantity of Paracetamol/).fill("1");
  await page.getByRole("button", { name: "Save draft" }).click();
  await expect(
    page.getByText("Someone changed this order. Reload to see their changes."),
  ).toBeVisible();
  await page.getByRole("button", { name: "Reload" }).click();
  await expect(page.getByLabel("Note (optional)")).toHaveValue("Changed by a colleague");
  await page.getByLabel(/^Quantity of Paracetamol/).fill("1");
  await page.getByRole("button", { name: "Review order" }).click();

  await expect(main(page).getByTestId("review-line")).toContainText("Fully reserved");
  await expect(page.getByTestId("what-happens")).toContainText(
    "until the order is picked or cancelled",
  );
  await page.getByRole("button", { name: "Confirm order" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "SO-00040" })).toBeVisible();
  await expect(main(page).getByText("Confirmed").first()).toBeVisible();
  await expect(main(page).getByTestId("order-item")).toContainText("290.00");

  // Lakeview Chemists is on hold: a draft is fine, confirming is not.
  await page
    .getByRole("navigation", { name: "Sales sections" })
    .getByRole("link", { name: "Sales orders" })
    .click();
  await main(page).getByRole("link", { name: "New order" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "New order" })).toBeVisible({
    timeout: 15_000,
  });
  await page.getByRole("combobox", { name: "Customer" }).fill("Lakeview");
  await page.getByRole("option", { name: /Lakeview Chemists/ }).click();
  await expect(page.getByText(/on hold: you can save a draft/)).toBeVisible();
  await page.getByLabel("Source warehouse").selectOption({ label: "Nairobi HQ" });
  await addMedicine(page, "Paracetamol", /Paracetamol \(synthetic\)/, "1");
  await page.getByRole("button", { name: "Review order" }).click();
  await expect(
    main(page)
      .getByText(/customer is on hold/)
      .first(),
  ).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByRole("button", { name: /^Confirm/ })).toBeDisabled();
});
