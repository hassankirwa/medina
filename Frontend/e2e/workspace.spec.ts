import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

test("modules follow the user's permissions", async ({ page }) => {
  // The admin is a super administrator with no branch: every organization module, none
  // of the branch work (telesales, sales orders, customers, inventory).
  await signInAs(page, "Hassan Kirwa");
  const grid = page.getByRole("list", { name: "Modules" });
  // My Tasks carries a count of what waits for the admin (catalogue reviews, price changes).
  await expect(grid.getByRole("link")).toHaveText([
    /My Tasks/,
    "Products",
    "Pricing & Margins",
    "Procurement",
    "Suppliers",
    "Planning",
    "Reports",
    "User Administration",
    "Audit Trail",
    "System Settings",
    "Accounts & Finance",
    "Payments",
  ]);
  await expectNoHorizontalScroll(page);
});

test("search filters modules and Enter opens the first", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku");
  const search = page.getByRole("searchbox", { name: "Search modules" });
  await search.fill("stock");
  await expect(page.getByRole("list", { name: "Modules" }).getByRole("link")).toHaveText([
    "Inventory",
  ]);
  await search.press("Enter");
  await expect(page).toHaveURL(/\/m\/inventory$/);
});

test("switching branch changes the working branch", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku");
  await page.getByRole("button", { name: /Switch branch/ }).click();
  // Dropdown on tablet and desktop, bottom sheet on phone; both expose the branches by name.
  await page
    .getByRole("radio", { name: /Kisumu branch/ })
    .or(page.getByRole("menuitemradio", { name: /Kisumu branch/ }))
    .click();
  await expect(page.getByText("Current branch:").locator("..")).toContainText("Kisumu branch");
});

test("a module page explains what is coming and links back", async ({ page }) => {
  await signInAs(page, "Daniel Ouma");
  await page.getByRole("link", { name: "Inventory" }).click();
  await expect(page.getByText(/Not built yet/)).toBeVisible();
  await expectNoHorizontalScroll(page);
  await page.getByRole("link", { name: "Back to workspace" }).click();
  await expect(page.getByRole("heading", { name: "Your workspace" })).toBeVisible();
});

test("Ctrl/⌘ K focuses module search", async ({ page, isMobile }) => {
  test.skip(isMobile, "keyboard shortcut is for desktop keyboards");
  await signInAs(page, "Grace Wanjiku");
  await expect(page.getByRole("heading", { name: "Your workspace" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+k");
  await expect(page.getByRole("searchbox", { name: "Search modules" })).toBeFocused();
});
