import { expect, test } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Stock transfers MAIN → branch (design D, ADR 0014), in mock mode. Seeded: TR-00001
// received, TR-00002 in transit (40 boxes of paracetamol), TR-00003 awaiting approval,
// TR-00004 approved with a line that has no cost.

test("finance sees the transfer values and what each side records", async ({ page }) => {
  await signInAs(page, "Joyce Otieno", "/inventory/transfers");
  await expect(page.getByRole("heading", { level: 1, name: "Stock transfers" })).toBeVisible();
  const list = page.getByRole("table", { name: /Stock transfers/ });
  await expect(list.getByRole("row")).toHaveCount(5);
  await expectNoHorizontalScroll(page);

  await page.getByLabel("Status").selectOption("dispatched");
  await expect(page).toHaveURL(/status=dispatched/);
  await expect(list.getByRole("row")).toHaveCount(2);
  await list.getByRole("link", { name: "TR-00002" }).click();

  await expect(page.getByRole("heading", { level: 1, name: /TR-00002/ })).toBeVisible();
  const lines = page.getByRole("table", { name: "Products on this transfer" });
  await expect(lines).toContainText("248.00");
  await expect(lines).toContainText("252.96");
  await expect(lines).toContainText("10,118.40");
  const totals = page.locator('dl[aria-label="Totals"]');
  await expect(totals).toContainText("KES 9,920.00");
  await expect(totals).toContainText("Internal transfer charge (2%)");
  await expect(totals).toContainText("KES 198.40");
  await expect(totals).toContainText("KES 10,118.40");
  await expect(page.getByRole("region", { name: "What each side records" })).toContainText(
    "252.96 / box",
  );
  await expectNoHorizontalScroll(page);
});

test("the warehouse sees no values, and a line without cost blocks dispatch", async ({ page }) => {
  await signInAs(page, "Peter Mwangi", "/inventory/transfers");
  await page
    .getByRole("table", { name: /Stock transfers/ })
    .getByRole("link", { name: "TR-00004" })
    .click();
  await expect(page.getByRole("heading", { level: 1, name: /TR-00004/ })).toBeVisible();
  await expect(
    page.getByText("Cost and transfer values are visible to finance and approvers only."),
  ).toBeVisible();
  await expect(page.getByRole("table", { name: "Products on this transfer" })).not.toContainText(
    "252.96",
  );
  await expect(page.getByText(/No cost recorded for Salbutamol/)).toBeVisible();
  await expect(page.getByText(/Dispatch is blocked/)).toBeVisible();
  // First expiry first: the June batch is suggested before November.
  const dispatch = page.getByRole("region", { name: /Dispatch from/ });
  await expect(dispatch.getByLabel("box from batch PCM-2406")).toHaveValue("15");
  await expect(dispatch.getByRole("button", { name: "Dispatch" })).toBeDisabled();
  await expectNoHorizontalScroll(page);
});

test("the branch receives with damaged and short, then requests from a product", async ({
  page,
}) => {
  await signInAs(page, "Mary Achieng", "/inventory/transfers?status=dispatched");
  await page
    .getByRole("table", { name: /Stock transfers/ })
    .getByRole("link", { name: "TR-00002" })
    .click();
  const receive = page.getByRole("region", { name: /Confirm received/ });
  await receive.getByLabel("Received of batch PCM-2406").fill("27");
  await receive.getByLabel("Damaged of batch PCM-2406").fill("2");
  await expect(receive).toContainText("Short: 1");
  await expectNoHorizontalScroll(page);
  await receive.getByRole("button", { name: "Confirm received" }).click();
  await expect(page.locator(".chip", { hasText: "Received" })).toBeVisible();
  await expect(page.locator(".chip", { hasText: "1 short, not settled" })).toBeVisible();
  await expect(page.getByRole("table", { name: "Products on this transfer" })).toContainText(
    "2 damaged",
  );

  // "Request stock from main" on a product opens a draft with its line.
  await page.goto("/products?q=para");
  await page
    .getByRole("table", { name: "Products" })
    .getByRole("link", { name: /Paracetamol/ })
    .click();
  await page.getByRole("link", { name: /Request stock from main/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "New stock transfer" })).toBeVisible();
  const draft = page.getByRole("list", { name: "Transfer lines" });
  await expect(draft).toContainText("SKU-000101");
  await draft.getByLabel(/Quantity of/).fill("40");
  await expect(draft.getByLabel("Unit")).toHaveValue("box");
  await page.getByRole("button", { name: "Save draft" }).click();

  await expect(page.getByRole("heading", { level: 1, name: /TR-00005/ })).toBeVisible();
  await page.getByRole("button", { name: "Submit for approval" }).click();
  await expect(page.locator(".chip", { hasText: "Awaiting approval" })).toBeVisible();
  // Mary approves at Mombasa only: the main warehouse decides.
  await expect(page.getByRole("button", { name: "Approve transfer" })).toHaveCount(0);
});

test("the director approves a request and the prices show before dispatch", async ({ page }) => {
  await signInAs(page, "Grace Wanjiku", "/inventory/transfers");
  await page
    .getByRole("table", { name: /Stock transfers/ })
    .getByRole("link", { name: "TR-00003" })
    .click();
  await expect(
    page.getByText("At today's cost: dispatch fixes the prices.", { exact: false }),
  ).toBeVisible();
  await page.getByRole("button", { name: "Approve transfer" }).click();
  await expect(page.locator(".chip", { hasText: "Ready to dispatch" })).toBeVisible();
  await expect(page.getByRole("list", { name: "Steps" })).toContainText("Approved");

  // Rejecting needs a reason.
  await page.getByRole("link", { name: "All transfers" }).click();
  await page
    .getByRole("table", { name: /Stock transfers/ })
    .getByRole("link", { name: "TR-00004" })
    .click();
  await page.getByRole("button", { name: "Cancel transfer" }).click();
  await expect(page.getByText("Say why it is cancelled.")).toBeVisible();
});
