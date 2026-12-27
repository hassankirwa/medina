import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Close the day and Daily reconciliation (plan `finance-revision` F5), in mock mode. Seeded:
// yesterday at the main branch was counted KES 500 short by a clerk who said why; a payment
// missing from the statement; till money on its way to Gulf. Every value is made up.

test("the head of branch counts today blind and approves yesterday's shortage", async ({
  page,
}) => {
  await signInAs(page, "Daniel Ouma", "/finance/close-day");
  const main = page.getByRole("main");
  await expect(main.getByRole("heading", { level: 1, name: "Close the day" })).toBeVisible();
  await expect(main.getByText("Expected", { exact: true })).toHaveCount(0);
  await expectNoHorizontalScroll(page);
  await main.getByLabel("Cash in the till, KES").fill("13000");
  await main.getByRole("button", { name: "Save the count" }).click();
  await expect(main.getByTestId("cash-difference")).toHaveText("The cash agrees");
  // Days close in order: yesterday first.
  await expect(main.getByText("An earlier day isn't closed yet.")).toBeVisible();
  await main.getByRole("region", { name: "Recent days" }).getByRole("button").nth(1).click();
  await expect(main.getByTestId("cash-difference")).toHaveText("KES 500.00 short");
  await expectNoHorizontalScroll(page);
  await main.getByRole("button", { name: "Approve the difference and close" }).click();
  await expect(main.getByText(/^Closed by/)).toBeVisible();
});

test("finance sees every branch, explains an item and confirms money moved", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/finance/reconciliation");
  const main = page.getByRole("main");
  await expect(main.getByRole("row")).toHaveCount(4);
  await expect(main.getByText("500.00 short")).toBeAttached();
  await expectNoHorizontalScroll(page);
  await main.getByRole("button", { name: "Explain" }).click();
  await page.getByLabel("What happened?").fill("Paid to the old till");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(main.getByRole("heading", { name: "Needs a person (1)" })).toBeVisible();
  await main.getByRole("button", { name: /^Confirm SYNFT001/ }).click();
  await expect(main.getByText("Everything moved is on both statements.")).toBeVisible();
});
