import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Order entry (plan `sales-module-unified` phases 2–3, designs U1–U6), in mock mode. Amina Yusuf
// works the call desk at Nairobi HQ. Coast Care Pharmacy: Amina Hassan on 0712 000 412,
// addresses "Main shop" (Nyali) and "Mtwapa outlet"; its callback "Confirm Mtwapa delivery days"
// is overdue. Panadol 500 mg: 220 boxes free at Nairobi, KES 320.00 a box. SO-00038 is a
// confirmed email order (EMAIL-01862, PO-2026-084). Every sign-in reloads the mock data: one
// sign-in per test.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");
const bar = (page: Page) => page.getByRole("region", { name: "Call in progress" });

async function signIn(page: Page, path: string) {
  await signInAs(page, "Amina Yusuf", path);
  await page.getByRole("radio", { name: /Nairobi HQ/ }).click();
}

/** "Find medicines": search, set the quantity on the row and add it to the order. */
async function addMedicine(page: Page, query: string, name: RegExp, qty: string) {
  await page.getByLabel("Search medicines").fill(query);
  const row = page.getByTestId("medicine-row").filter({ hasText: name }).first();
  await row.getByRole("textbox", { name: /^Quantity to add/ }).fill(qty);
  await row.getByRole("button", { name: /^Add / }).click();
}

test("an incoming call is logged, the order is taken under the call bar, confirmed, and the call ends with it", async ({
  page,
}) => {
  await signIn(page, "/telesales");
  await expect(page.getByRole("heading", { level: 1, name: "My call desk" })).toBeVisible({
    timeout: 15_000,
  });

  // U1: the popup finds the caller by number.
  await main(page).getByRole("button", { name: "Log incoming call" }).click();
  const popup = page.getByRole("dialog", { name: /Incoming call/ });
  await popup.getByLabel("Caller's number").fill("0712 000 412");
  await expect(popup.getByTestId("incoming-customer")).toHaveText("Coast Care Pharmacy");
  await expect(popup).toContainText("Existing customer matched");
  await expect(popup).toContainText("Amina Hassan");
  await expect(popup).toContainText("+254 7XX XXX 412");
  await popup.getByRole("button", { name: "Answer & open order" }).click();

  // U2: "New sales order" under the call bar, with the customer strip and the credit.
  await expect(page.getByRole("heading", { level: 1, name: "New sales order" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(bar(page)).toContainText("Connected · Amina Hassan");
  await expect(bar(page)).toContainText("+254 7XX XXX 412");
  // The crumb names the page as its title does (hidden on phones, so read its text).
  await expect(page.locator('nav[aria-label="Breadcrumb"]')).toContainText("New sales order");
  await expect(page.getByTestId("entry-chip")).toHaveText("Phone · Incoming call");
  await expect(page.getByTestId("customer-strip")).toContainText("Coast Care Pharmacy");
  await expect(page.getByTestId("customer-strip")).toContainText("Available credit");
  await addMedicine(page, "Panadol", /Panadol 500 mg/, "2");
  await expect(page.getByTestId("order-line")).toContainText("KES 320.00 × 2");
  await expect(page.getByTestId("entry-total")).toContainText("KES 640.00");
  await expectNoHorizontalScroll(page);

  await page.getByRole("button", { name: "Review order" }).click();
  await expect(page).toHaveURL(/\/review$/, { timeout: 15_000 });
  await expect(bar(page)).toBeVisible();
  await page.getByRole("button", { name: "Confirm order" }).click();

  // The order: confirmed, the call still on top; ending it links the order.
  await expect(page).toHaveURL(/\/sales\/orders\/[0-9a-f-]+$/);
  await expect(main(page).getByText("Confirmed").first()).toBeVisible();
  await expect(page.getByTestId("provenance")).toContainText(/Reference CALL-\d+/);
  await bar(page).getByRole("button", { name: "End call" }).click();
  const end = page.getByRole("dialog", { name: "End call" });
  await expect(end.getByLabel("Outcome")).toHaveValue("order_taken");
  await end.getByRole("button", { name: "End call" }).click();
  await expect(end).toBeHidden();
  await expect(bar(page)).toBeHidden();
  await expect(page.getByTestId("order-call")).toContainText(/CALL-\d+/);
  await expect(page.getByTestId("activity")).toContainText("Order confirmed · Amina Yusuf");
});

test("a callback opens the callback order; a draft is saved under the call and the callback completes", async ({
  page,
}) => {
  await signIn(page, "/telesales");
  const row = main(page)
    .getByTestId("desk-callback")
    .filter({ hasText: "Confirm Mtwapa delivery days" });
  await expect(row).toContainText("Overdue", { timeout: 15_000 });
  await expect(row).toContainText("Amina Hassan");
  await row.getByRole("button", { name: /Call now/ }).click();

  // U3: "Callback order" with the reason.
  await expect(page.getByRole("heading", { level: 1, name: "Callback order" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByTestId("entry-chip")).toHaveText("Phone · Outgoing call");
  await expect(main(page)).toContainText("Reason: Confirm Mtwapa delivery days");
  await expect(page.getByTestId("customer-strip")).toContainText("Coast Care Pharmacy");
  await addMedicine(page, "Panadol", /Panadol 500 mg/, "1");
  await page.getByRole("button", { name: "Save draft" }).click();

  // The draft keeps its number and the call bar.
  await expect(page.getByRole("status").filter({ hasText: /Draft SO-\d+ saved/ })).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByTestId("order-code")).toHaveText(/SO-\d+/);
  await expect(page.getByRole("heading", { level: 1, name: "Callback order" })).toBeVisible();

  // Ending the call with its outcome completes the callback.
  await bar(page).getByRole("button", { name: "End call" }).click();
  const end = page.getByRole("dialog", { name: "End call" });
  await expect(end).toContainText("“Confirm Mtwapa delivery days” is completed with this outcome");
  await end.getByRole("button", { name: "End call" }).click();
  await expect(end).toBeHidden();
  await page
    .getByRole("navigation", { name: "Sales sections" })
    .getByRole("link", { name: "My call desk" })
    .click();
  await expect(
    main(page).getByTestId("desk-callback").filter({ hasText: "Confirm Mtwapa delivery days" }),
  ).toHaveCount(0, { timeout: 15_000 });
});

test("an email order keeps its subject, where to deliver and the customer's file", async ({
  page,
}) => {
  await signIn(page, "/sales/orders/new");
  await expect(page.getByRole("heading", { level: 1, name: "New order" })).toBeVisible({
    timeout: 15_000,
  });
  await page.getByRole("group", { name: "Channel" }).getByText("Email").click();

  // U4: the provenance card.
  await expect(page.getByRole("heading", { level: 1, name: "Email order" })).toBeVisible();
  await expect(page.getByTestId("entry-chip")).toHaveText("Email · Manual entry");
  await page.getByRole("combobox", { name: "Customer" }).fill("Coast");
  await page.getByRole("option", { name: /Coast Care Pharmacy/ }).click();
  await page.getByLabel("Email subject").fill("Weekly stock order");
  await page.getByLabel("Email reference").fill("EMAIL-01900");
  // The delivery location starts with the customer's saved address and can be retyped: a new
  // place for this order (the Customer PO field and the Delivery list are gone).
  await expect(page.getByLabel("Customer PO")).toHaveCount(0);
  const place = page.getByLabel("Delivery location");
  await expect(place).not.toHaveValue("", { timeout: 15_000 });
  await place.fill("Bamburi road, gate 4");
  // The sale is the signed-in user's: shown, not chosen.
  await expect(page.getByTestId("salesperson")).toHaveText("Amina Yusuf");
  await expect(page.getByRole("combobox", { name: "Salesperson" })).toHaveCount(0);
  await page.getByLabel("Attachment").setInputFiles({
    name: "weekly-po.pdf",
    mimeType: "application/pdf",
    buffer: Buffer.from("%PDF-1.4\n%mock\n"),
  });
  await expect(page.getByTestId("attachment-pending")).toContainText("weekly-po.pdf");
  await page.getByLabel("Attachment").setInputFiles({
    name: "notes.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("not a PO"),
  });
  await expect(page.getByRole("alert").filter({ hasText: "notes.txt" })).toContainText(
    "attach a PDF, PNG, JPEG or WebP file",
  );
  await addMedicine(page, "Panadol", /Panadol 500 mg/, "3");
  await expectNoHorizontalScroll(page);

  // Saving uploads the file; it shows with View.
  await page.getByRole("button", { name: "Save draft" }).click();
  await expect(page.getByTestId("attachment")).toContainText("weekly-po.pdf", {
    timeout: 15_000,
  });
  await page.getByRole("button", { name: "Review order" }).click();
  await page.getByRole("button", { name: "Confirm order" }).click();

  await expect(page).toHaveURL(/\/sales\/orders\/[0-9a-f-]+$/, { timeout: 15_000 });
  const provenance = page.getByTestId("provenance");
  await expect(provenance).toContainText("Reference EMAIL-01900");
  await expect(provenance).toContainText("Subject Weekly stock order");
  await expect(main(page).getByRole("region", { name: "Delivery" })).toContainText(
    "Bamburi road, gate 4",
  );
  await expect(provenance).not.toContainText("Received by");
  await expect(provenance).not.toContainText("Entered by");
  await expect(provenance.getByTestId("attachment")).toContainText("weekly-po.pdf");
  await expect(page.getByTestId("activity")).toContainText("File attached · Amina Yusuf");

  // The list finds it by its reference (the API searches).
  await page
    .getByRole("navigation", { name: "Sales sections" })
    .getByRole("link", { name: "Sales orders" })
    .click();
  await page.getByRole("searchbox", { name: "Search orders" }).fill("EMAIL-01900");
  await expect(page).toHaveURL(/q=EMAIL-01900/);
  await expect(main(page).getByTestId(/order-(row|card)/)).toHaveCount(1, { timeout: 15_000 });
});

test("⋯ → Edit delivery address changes a confirmed order's delivery", async ({
  page,
  isMobile,
}) => {
  await signIn(page, "/sales/orders");
  await expect(page.getByRole("heading", { level: 1, name: "Sales orders" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(
    main(page)
      .getByTestId(isMobile ? "order-card" : "order-row")
      .filter({ hasText: "SO-00038" }),
  ).toBeVisible({ timeout: 15_000 });
  await main(page).getByRole("button", { name: "Actions for SO-00038" }).click();
  await page.getByRole("menuitem", { name: "Edit delivery address" }).click();

  const dialog = page.getByRole("dialog", { name: "Edit delivery address" });
  await expect(dialog).toContainText("SO-00038");
  await dialog.getByLabel("Deliver to").selectOption("Mtwapa outlet");
  await dialog.getByRole("button", { name: "Save delivery" }).click();
  await expect(dialog).toBeHidden();
  await expect(page).not.toHaveURL(/delivery=true/);
  await expect(main(page).getByRole("region", { name: "Delivery" })).toContainText(
    "Customer · Mtwapa outlet",
  );
  await expect(page.getByTestId("activity")).toContainText("Delivery changed · Amina Yusuf");
  await expectNoHorizontalScroll(page);

  // Back to the shop, from the order itself.
  await main(page).getByRole("button", { name: "Edit delivery address" }).click();
  await dialog.getByLabel("Deliver to").selectOption("Main shop");
  await dialog.getByRole("button", { name: "Save delivery" }).click();
  await expect(main(page).getByRole("region", { name: "Delivery" })).toContainText(
    "Customer · Main shop",
  );
});

test("a new customer is added on the order, pays first and the order waits for payment", async ({
  page,
}) => {
  await signIn(page, "/sales/orders");
  // Medina is not a shop: no walk-in sale.
  await expect(page.getByRole("link", { name: "Walk-in sale" })).toHaveCount(0);
  await page.getByRole("link", { name: "New order" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "New order" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByRole("group", { name: "Channel" })).not.toContainText("Walk-in");

  await page.getByRole("button", { name: "Add new customer" }).click();
  const box = page.getByRole("group", { name: "Add new customer" });
  await box.getByRole("button", { name: "Add customer" }).click();
  await expect(box).toContainText("Enter the customer's name.");
  await box.getByLabel("Name").fill("Lakeview Chemist");
  await box.getByLabel("Customer type").selectOption("clinic");
  await box.getByLabel("Phone").fill("0711 000 222");
  await box.getByLabel("Delivery location").fill("Kenyatta Street, opposite the bus park");
  await box.getByRole("button", { name: "Add customer" }).click();

  // The customer is on the order with the place typed for it.
  await expect(main(page).getByText("Lakeview Chemist").first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByLabel("Delivery location")).toHaveValue(
    "Kenyatta Street, opposite the bus park",
  );
  await addMedicine(page, "Panadol", /Panadol 500 mg/, "2");
  await expectNoHorizontalScroll(page);
  await page.getByRole("button", { name: "Review order" }).click();
  await expect(main(page)).toContainText("This customer pays first", { timeout: 15_000 });
  await page.getByRole("button", { name: "Confirm & send to finance" }).click();

  // Held for finance, not for the warehouse.
  await expect(page).toHaveURL(/\/sales\/orders\/[0-9a-f-]+$/, { timeout: 15_000 });
  await expect(main(page)).toContainText("Awaiting payment");
  await expect(main(page).getByRole("region", { name: "Delivery" })).toContainText(
    "Kenyatta Street, opposite the bus park",
  );
});
