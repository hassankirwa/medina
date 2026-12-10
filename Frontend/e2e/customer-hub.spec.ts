import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// The customer page as the hub (plan `customer-hub` H1), in mock mode. Seeded: Coast Care
// Pharmacy CUS-00118 (Mombasa) with a licence expiring in 20 days and four contacts, Salim Omar
// the primary accounts contact. Mary Achieng heads Mombasa and keeps its customers. Every
// sign-in reloads the page and so the mock data: each test signs in once.

const COAST = "/customers/c2000000-0000-4000-8000-000000000118";
const main = (page: Page) => page.getByRole("main");

test("the header warns of the expiring licence and the tabs come from the registry", async ({
  page,
}) => {
  await signInAs(page, "Mary Achieng", COAST);
  await expect(page.getByRole("heading", { level: 1, name: "Coast Care Pharmacy" })).toBeVisible();
  await expect(
    page.getByRole("status").filter({ hasText: "Licence expires in 20 days" }),
  ).toBeVisible();
  const tabs = page.getByRole("navigation", { name: "Customer sections" });
  // The head of branch takes callbacks (`sales.callback.manage`), so Calls is listed too.
  for (const name of [
    "Overview",
    "Orders",
    "Calls & callbacks",
    "Pricing",
    "Credit",
    "Documents",
    "History",
  ])
    await expect(tabs.getByRole("link", { name, exact: true })).toBeVisible();
  await expect(main(page).getByText("Licence valid until")).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("the head of branch adds, edits and removes one contact at a time", async ({ page }) => {
  await signInAs(page, "Mary Achieng", COAST);
  // A table on wider screens, a list on a phone.
  const contacts = main(page).getByRole("region", { name: /^Contacts/ });
  const row = (name: string) => contacts.locator("tr, li").filter({ hasText: name });
  await expect(contacts.getByText("Salim Omar")).toBeVisible();

  await main(page).getByRole("button", { name: "Add contact" }).click();
  const add = page.getByRole("dialog", { name: "Add contact" });
  await add.getByLabel("Name").fill("Halima Said");
  await add.getByLabel("Purpose").selectOption("accounts");
  await add.getByLabel("Phone (optional)").fill("12");
  await add.getByLabel("Receives invoices").check();
  await add.getByRole("button", { name: "Add contact" }).click();
  // The API names the contact's own field.
  await expect(add.getByText(/Kenyan phone number/)).toBeVisible();
  await add.getByLabel("Phone (optional)").fill("0712 000 999");
  await add.getByRole("button", { name: "Add contact" }).click();
  await expect(add).toBeHidden();
  const halima = row("Halima Said");
  await expect(halima).toContainText("Invoices");

  await halima.getByRole("button", { name: "Edit Halima Said" }).click();
  const edit = page.getByRole("dialog", { name: "Edit Halima Said" });
  await edit.getByLabel("Name").fill("Halima Said Ali");
  await edit.getByLabel("Receives statements").check();
  await edit.getByRole("button", { name: "Save contact" }).click();
  await expect(edit).toBeHidden();
  const renamed = row("Halima Said Ali");
  await expect(renamed).toContainText("Statements");

  await renamed.getByRole("button", { name: "Remove Halima Said Ali" }).click();
  const remove = page.getByRole("dialog", { name: "Remove Halima Said Ali?" });
  await remove.getByRole("button", { name: "Remove contact" }).click();
  await expect(remove).toBeHidden();
  await expect(contacts.getByText("Halima Said Ali")).toHaveCount(0);
  await expect(contacts.getByText("Salim Omar")).toBeVisible();
});

test("a licence scan is uploaded, downloaded and removed", async ({ page }) => {
  await signInAs(page, "Mary Achieng", `${COAST}?tab=documents`);
  const section = main(page).getByRole("region", { name: "Documents" });
  await expect(section.getByText(/No documents yet/)).toBeVisible();

  await section.getByRole("button", { name: "Upload document" }).click();
  const dialog = page.getByRole("dialog", { name: "Upload document" });
  await dialog.getByLabel("File").setInputFiles({
    name: "not-a-scan.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("plain text"),
  });
  await dialog.getByRole("button", { name: "Upload" }).click();
  await expect(dialog.getByText("must be a PDF, JPEG or PNG file")).toBeVisible();
  await dialog.getByLabel("File").setInputFiles({
    name: "ppb-licence-2027.pdf",
    mimeType: "application/pdf",
    buffer: Buffer.from("%PDF-1.4\n% synthetic test licence\n%%EOF\n"),
  });
  await dialog.getByLabel("Note (optional)").fill("Renewed licence");
  await dialog.getByRole("button", { name: "Upload" }).click();
  await expect(dialog).toBeHidden();

  const list = section.getByRole("list", { name: "Documents" });
  await expect(list.getByText("ppb-licence-2027.pdf")).toBeVisible();
  // The tab counts it.
  await expect(
    page
      .getByRole("navigation", { name: "Customer sections" })
      .getByRole("link", { name: "Documents", exact: true }),
  ).toHaveText(/Documents\s*1/);
  const download = page.waitForEvent("download");
  await list.getByRole("button", { name: "Download ppb-licence-2027.pdf" }).click();
  expect((await download).suggestedFilename()).toBe("ppb-licence-2027.pdf");

  await list.getByRole("button", { name: "Remove ppb-licence-2027.pdf" }).click();
  await page
    .getByRole("dialog", { name: "Remove ppb-licence-2027.pdf?" })
    .getByRole("button", { name: "Remove document" })
    .click();
  await expect(section.getByText(/No documents yet/)).toBeVisible();
});

test("the agreement form picks the customer with the shared picker", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/customers/agreements/new");
  const picker = page.getByRole("combobox", { name: "Customer" });
  await picker.fill("salim");
  const option = page.getByRole("option", { name: /Coast Care Pharmacy/ });
  await expect(option).toContainText("CUS-00118");
  await option.click();
  const chip = page.getByTestId("customer-chip");
  await expect(chip).toContainText("Coast Care Pharmacy");
  await expect(chip).toContainText("Active");
  // Its home branch is offered as the selling site.
  await expect(page.getByLabel("Selling site")).toHaveValue(/.+/);
  await page.getByRole("button", { name: "Change" }).click();
  await expect(page.getByRole("combobox", { name: "Customer" })).toHaveValue("");
});
