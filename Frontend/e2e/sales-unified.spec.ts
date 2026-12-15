import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// The unified Sales module (plan `sales-module-unified` phase 1), in mock mode: one Sales tile,
// the Sales orders table with its ⋯ menu, the order detail (designs U5/U6) and the Customers tab.
// Seeded for Amina Yusuf at Nairobi HQ: SO-00038 confirmed with backorders, SO-00039 awaiting
// approval, SO-00040 a draft (Mombasa). Every sign-in reloads the mock data: one per test.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");
const sections = (page: Page) => page.getByRole("navigation", { name: "Sales sections" });

test("the Sales tile opens the module; the ⋯ menu offers the row's actions; a row opens the order", async ({
  page,
  isMobile,
}) => {
  await signInAs(page, "Amina Yusuf");
  await page.getByRole("radio", { name: /Nairobi HQ/ }).click();
  const grid = page.getByRole("list", { name: "Modules" });
  await expect(grid.getByRole("link", { name: "Telesales" })).toHaveCount(0);
  await expect(grid.getByRole("link", { name: "Sales Orders" })).toHaveCount(0);
  await grid.getByRole("link", { name: "Sales", exact: true }).click();

  // An agent lands on the call desk; every tab their rights allow is there.
  await expect(page.getByRole("heading", { level: 1, name: "My call desk" })).toBeVisible({
    timeout: 15_000,
  });
  for (const tab of ["My call desk", "Sales orders", "Callbacks", "Call history", "Customers"])
    await expect(sections(page).getByRole("link", { name: tab, exact: true })).toBeVisible();
  await expect(sections(page).getByRole("link", { name: "My call desk" })).toHaveAttribute(
    "aria-current",
    "page",
  );

  await sections(page).getByRole("link", { name: "Sales orders" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Sales orders" })).toBeVisible({
    timeout: 15_000,
  });
  const rows = main(page).getByTestId(isMobile ? "order-card" : "order-row");
  await expect(rows.filter({ hasText: "SO-00039" })).toContainText("Awaiting approval");

  // Search and status live in the URL.
  await page.getByRole("searchbox", { name: "Search orders" }).fill("uhuru");
  await expect(page).toHaveURL(/q=uhuru/);
  await expect(rows.filter({ hasText: "Coast Care" })).toHaveCount(0);
  await page.getByRole("searchbox", { name: "Search orders" }).fill("");
  await expectNoHorizontalScroll(page);

  // ⋯ on a confirmed order: view, call, email, WhatsApp, summary, cancel; no draft actions.
  const menuButton = main(page).getByRole("button", { name: "Actions for SO-00038" });
  await menuButton.click();
  const menu = page.getByRole("menu");
  await expect(menu.getByRole("menuitem", { name: "Email customer" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(menu.getByRole("menuitem")).toHaveText([
    "View order",
    "Call customer",
    "Email customer",
    "WhatsApp customer",
    "Edit delivery address",
    "Download order summary",
    "Cancel order",
  ]);
  await expect(menu.getByRole("menuitem", { name: "Email customer" })).toHaveAttribute(
    "href",
    /^mailto:.+\?subject=Your%20order%20SO-00038/,
  );
  await expect(menu.getByRole("menuitem", { name: "WhatsApp customer" })).toHaveAttribute(
    "href",
    /^https:\/\/wa\.me\/254\d+\?text=Order%20SO-00038/,
  );
  // Escape closes the menu and gives focus back to ⋯, without opening the order.
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
  await expect(menuButton).toBeFocused();
  await expect(page).toHaveURL(/\/sales\/orders(\?|$)/);

  // A row opens the order (the number is the keyboard way in).
  if (isMobile) await main(page).getByRole("link", { name: "SO-00038" }).click();
  else await rows.filter({ hasText: "SO-00038" }).getByText("Coast Care Pharmacy").click();
  await expect(
    page.getByRole("heading", { level: 1, name: /Order confirmed\s*SO-00038/ }),
  ).toBeVisible({
    timeout: 15_000,
  });
  const steps = main(page).getByRole("list", { name: "Order progress" });
  await expect(steps).toContainText("Confirmed");
  await expect(steps.locator("[aria-current=step]")).toContainText("Awaiting allocation");
  await expect(steps).not.toContainText("Branch received");
  await expect(main(page).getByTestId("status-summary")).toContainText("Awaiting allocation");
  await expect(main(page).getByTestId("order-item")).toHaveCount(2);
  await expect(main(page)).not.toContainText(/discount/i);
  await expect(main(page).getByRole("region", { name: "Delivery" })).toContainText("Nairobi HQ");
  await expect(main(page).getByTestId("activity")).toContainText("Order confirmed · Amina Yusuf");
  await expectNoHorizontalScroll(page);

  // "Cancel order" from the menu opens the order with the reason dialog up.
  await main(page).getByRole("link", { name: "Back to Sales orders" }).click();
  await main(page).getByRole("button", { name: "Actions for SO-00039" }).click();
  await page.getByRole("menuitem", { name: "Cancel order" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("Cancel order SO-00039");
  await dialog.getByRole("button", { name: "Keep it" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page).not.toHaveURL(/cancel=/);
});

test("old module links still work and Customers opens inside Sales", async ({ page }) => {
  await signInAs(page, "Amina Yusuf", "/m/sales-orders");
  await page.getByRole("radio", { name: /Nairobi HQ/ }).click();
  await expect(page).toHaveURL(/\/sales\/orders$/, { timeout: 15_000 });
  await expect(page.getByRole("heading", { level: 1, name: "Sales orders" })).toBeVisible({
    timeout: 15_000,
  });

  await sections(page).getByRole("link", { name: "Customers" }).click();
  await expect(page).toHaveURL(/\/sales\/customers$/);
  await expect(page.getByRole("heading", { level: 1, name: "Customers" })).toBeVisible({
    timeout: 15_000,
  });
  await main(page).getByRole("link", { name: "Coast Care Pharmacy", exact: true }).first().click();
  await expect(page).toHaveURL(/\/sales\/customers\/[0-9a-f-]+$/);
  await expect(page.getByRole("heading", { level: 1, name: "Coast Care Pharmacy" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(sections(page).getByRole("link", { name: "Customers" })).toHaveAttribute(
    "aria-current",
    "page",
  );
});
