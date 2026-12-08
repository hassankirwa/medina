import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Customer price agreements (sales designs S5a, S5b, S2d; BD-52), in mock mode. Seeded:
// AG-0003 Coast Care Pharmacy at Mombasa, metronidazole box 372.00 in force, with an amendment
// by Joyce Otieno (finance) waiting: paracetamol box 280.00 and strip 26.00 (under its minimum).
// AG-0002 Lakeview Chemists at Kisumu; AG-0001 (expired) and AG-0004 (draft) Uhuru Clinic at
// Nairobi HQ. Mombasa's own list sells paracetamol at 290.00 a wholesale box. Every
// sign-in reloads the page and so the mock data: each test signs in once.

const main = (page: Page) => page.getByRole("main");

function isoDaysFromToday(n: number): string {
  const d = new Date();
  d.setDate(d.getDate() + n);
  const p = (v: number) => String(v).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

test("finance drafts a new agreement and submits it", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/customers/agreements");
  await expect(page.getByRole("heading", { level: 1, name: "Price agreements" })).toBeVisible();
  await expect(main(page).getByRole("link", { name: "AG-0003" })).toBeVisible();
  await main(page).getByRole("link", { name: "New agreement" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "New price agreement" })).toBeVisible();

  await page.getByRole("button", { name: "Save draft" }).click();
  await expect(page.getByText("Choose the customer.")).toBeVisible();
  await expect(page.getByText("Add at least one price.")).toBeVisible();

  await page.getByRole("combobox", { name: "Customer" }).fill("Lakeview");
  await page.getByRole("option", { name: /Lakeview Chemists/ }).click();
  await page.getByLabel("Selling site").selectOption({ label: "Nairobi HQ" });
  await page.getByLabel("Last day").fill(isoDaysFromToday(60));
  await page.getByLabel("Reason (required)").fill("Second outlet opened; buys by the box");
  await page.getByRole("button", { name: "Add a price" }).click();
  await page.getByPlaceholder("Name, brand or stock code").fill("Metronidazole");
  await page
    .getByRole("list", { name: "Matching stock items" })
    .getByRole("button")
    .first()
    .click();
  await page.getByLabel(/^Agreed price for/).fill("330.00");
  await page.getByRole("button", { name: "Save draft" }).click();

  await expect(
    page.getByRole("heading", { level: 1, name: /AG-0005 · Lakeview Chemists/ }),
  ).toBeVisible();
  await expect(main(page).getByText("Draft", { exact: true }).first()).toBeVisible();
  const proposed = main(page).getByRole("table", { name: "Proposed prices" });
  await expect(proposed).toContainText("KES 330.00");
  await page.getByRole("button", { name: "Submit for approval" }).click();
  await expect(main(page).getByText("Awaiting approval", { exact: true }).first()).toBeVisible();
  await expect(
    main(page).getByText("You created this. Another approver must decide."),
  ).toBeVisible();
  await expectNoHorizontalScroll(page);
});

test("the approver must tick the override and give a reason on the amendment", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/customers/agreements?ending=false");
  await main(page).getByRole("link", { name: "AG-0003" }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: /AG-0003 · Coast Care Pharmacy/ }),
  ).toBeVisible();
  await expect(main(page).getByText("Amendment awaiting approval").first()).toBeVisible();
  await expect(
    main(page).getByText("1 line is below the branch minimum.", { exact: false }),
  ).toBeVisible();

  const approve = page.getByRole("button", { name: "Approve price change" });
  await expect(approve).toBeDisabled();
  await page.getByLabel("Approve below the minimum markup").check();
  await approve.click();
  await expect(page.getByText("Say why you approve below the minimum.")).toBeVisible();
  await page.getByLabel("Approver comment (required)").fill("Matches the coast tender");
  await approve.click();

  await expect(main(page).getByRole("heading", { name: "Proposed amendment" })).toHaveCount(0);
  const prices = main(page).getByRole("table", { name: /Agreed prices at Mombasa/ });
  await expect(prices).toContainText("KES 280.00");
  await expect(prices).toContainText("KES 26.00");
  await expect(main(page).getByText("Approved below the minimum markup (override)")).toBeVisible();
});

test("the requester sees a disabled approve and can withdraw", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/customers/agreements");
  await main(page).getByRole("link", { name: "AG-0003" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /AG-0003/ })).toBeVisible();
  await expect(page.getByRole("button", { name: "Approve price change" })).toBeDisabled();
  await expect(
    main(page).getByText("You created this. Another approver must decide."),
  ).toBeVisible();
  await expect(page.getByRole("button", { name: "Propose amendment" })).toHaveCount(0);
  await page.getByRole("button", { name: "Withdraw" }).click();
  await expect(main(page).getByRole("heading", { name: "Proposed amendment" })).toHaveCount(0);
  await expect(main(page).getByRole("link", { name: "Propose amendment" })).toBeVisible();
});

test("telesales sees agreed and list prices but no minimum or margin", async ({ page }) => {
  await signInAs(page, "Amina Yusuf", "/customers/agreements");
  await page.getByRole("radio", { name: /Mombasa/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Price agreements" })).toBeVisible();
  await expect(main(page).getByRole("link", { name: "New agreement" })).toHaveCount(0);
  await main(page).getByRole("link", { name: "AG-0003" }).click();
  const prices = main(page).getByRole("table", { name: /Agreed prices at Mombasa/ });
  await expect(prices.getByRole("columnheader", { name: "Agreed price" })).toBeVisible();
  await expect(prices.getByRole("columnheader", { name: /Branch list/ })).toBeVisible();
  await expect(prices).toContainText("KES 372.00");
  await expect(prices.getByRole("columnheader", { name: "Minimum" })).toHaveCount(0);
  await expect(prices.getByRole("columnheader", { name: "Margin" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Approve price change" })).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});

test("the pricing tab shows what the customer pays and where it comes from", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/customers");
  await main(page).getByRole("link", { name: "Coast Care Pharmacy", exact: true }).click();
  await page.getByRole("link", { name: "Pricing", exact: true }).click();
  await expect(main(page).getByRole("heading", { name: "Price level & agreements" })).toBeVisible();
  await expect(main(page).getByRole("link", { name: "AG-0003" })).toBeVisible();
  await expect(main(page).getByRole("table", { name: /Prices agreed in AG-0003/ })).toContainText(
    "KES 372.00",
  );

  const pays = main(page).getByRole("region", { name: "What this customer pays" });
  await expect(pays.getByLabel("Selling branch")).toHaveValue(/.+/);
  await pays.getByPlaceholder("Name, brand or stock code").fill("Metronidazole");
  await pays
    .getByRole("list", { name: "Matching stock items" })
    .getByRole("button")
    .first()
    .click();
  await expect(pays.getByRole("table")).toContainText("Agreement AG-0003");
  await expect(pays.getByRole("table")).toContainText("KES 372.00");

  await pays.getByRole("button", { name: "Change product" }).click();
  await pays.getByPlaceholder("Name, brand or stock code").fill("Paracetamol");
  await pays
    .getByRole("list", { name: "Matching stock items" })
    .getByRole("button")
    .first()
    .click();
  await expect(pays.getByRole("table")).toContainText("KES 290.00");
  await expect(pays.getByRole("table")).toContainText("Mombasa branch list");
  // Mombasa's 27.50 strip is a retail price; this wholesale customer has none for a strip.
  await expect(pays.getByRole("row", { name: /strip/ })).toContainText("No price");
  await pays.getByLabel("Selling branch").selectOption({ label: "Nairobi HQ" });
  await expect(pays.getByRole("table")).toContainText("Organization list");
  await expect(
    pays.getByText("The price is frozen on the order line at confirmation."),
  ).toBeVisible();
});
