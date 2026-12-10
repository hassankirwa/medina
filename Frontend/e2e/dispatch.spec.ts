import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Dispatch and delivery (designs D1 Ready, D2 run, D3 delivery note, D4 proof of delivery
// recorded at a desk, BD-49; plan `sales-delivery` step 3.2), in mock mode. Seeded at Nairobi
// HQ: SO-00032 packed in 2 cartons for Neema Mini Mart (a plain customer); SO-00033 on the
// road on DR-00002 since yesterday; DR-00001 completed. Peter Mwangi plans and records runs.
// Every sign-in reloads the page and so the mock data: each test signs in once.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");

test("a dispatcher plans a run, dispatches it, records the delivery and keeps the signed note", async ({
  page,
}) => {
  await signInAs(page, "Peter Mwangi", "/dispatch");
  await expect(page.getByRole("heading", { level: 1, name: "Ready to dispatch" })).toBeVisible({
    timeout: 15_000,
  });
  const neema = main(page).getByTestId("ready-order").filter({ hasText: "SO-00032" });
  await expect(neema).toContainText("2 cartons", { timeout: 15_000 });
  await expectNoHorizontalScroll(page);

  // D3: the plain customer's note has no seller name, but batch and expiry.
  await neema.getByRole("link", { name: "Delivery note" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Delivery note" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.locator("article")).toHaveAttribute("data-style", "plain");
  await expect(page.getByTestId("print-seller")).toHaveCount(0);
  await expect(page.getByTestId("note-line")).toContainText("SYN-PA-2406");
  await expect(page.getByText("Received by (name and signature)")).toBeVisible();
  await page.goBack();

  // D1: plan the run.
  await main(page).getByRole("checkbox", { name: "Add SO-00032 to the run" }).check();
  await main(page).getByLabel("Vehicle").fill("KDB 221C");
  await main(page).getByLabel("Driver").fill("Joseph Otieno");
  await main(page).getByRole("button", { name: "Plan the run" }).click();
  await expect(page).toHaveURL(/\/dispatch\/runs\//);
  await expect(page.getByRole("heading", { level: 1, name: "DR-00003" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(main(page).getByTestId("run-status")).toHaveText("Planned");

  // D2: the vehicle leaves; D4: the outcome is recorded when the driver is back.
  await main(page)
    .getByRole("button", { name: /Dispatch: vehicle left/ })
    .click();
  await expect(main(page).getByTestId("run-status")).toHaveText("On the road", { timeout: 15_000 });
  const stop = main(page).getByTestId("stop").first();
  await stop.getByRole("button", { name: "Record outcome" }).click();
  await stop.getByRole("button", { name: "Save the outcome" }).click();
  await expect(stop.getByText("Say who signed for it.")).toBeVisible();
  await stop.getByLabel("Received by").fill("Neema Atieno");
  await stop.getByRole("button", { name: "Save the outcome" }).click();
  await expect(stop.getByTestId("stop-outcome")).toContainText("Received by Neema Atieno", {
    timeout: 15_000,
  });
  await expect(main(page).getByTestId("run-status")).toHaveText("Completed");

  // The signed note: a PDF is kept; a text file is refused.
  const file = stop.getByLabel("Signed note for stop 1");
  await file.setInputFiles({
    name: "note.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("hello"),
  });
  await expect(stop.getByText("Keep a PDF or a JPEG photo of the signed note.")).toBeVisible({
    timeout: 15_000,
  });
  await file.setInputFiles({
    name: "note.pdf",
    mimeType: "application/pdf",
    buffer: Buffer.from("%PDF-1.4\n% signed\n"),
  });
  await expect(stop.getByRole("button", { name: "Signed note", exact: true })).toBeVisible({
    timeout: 15_000,
  });
  await expectNoHorizontalScroll(page);
});

test("a run left open is closed with a failed stop, and the order is ready again", async ({
  page,
}) => {
  await signInAs(page, "Peter Mwangi", "/dispatch/runs?status=dispatched");
  await expect(page.getByRole("heading", { level: 1, name: "Delivery runs" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(main(page).getByTestId("run")).toHaveCount(1, { timeout: 15_000 });
  await page.getByRole("combobox", { name: "Status" }).selectOption("");
  await expect(page).not.toHaveURL(/status=/);
  await expect(main(page).getByTestId("run")).toHaveCount(2);
  await main(page).getByRole("link", { name: "DR-00002" }).click();

  const stop = main(page).getByTestId("stop").first();
  await stop.getByRole("button", { name: "Record outcome" }).click();
  await stop.getByRole("radio", { name: "Not delivered" }).check();
  await stop.getByLabel("Why not delivered").selectOption("closed");
  await stop.getByRole("button", { name: "Save the outcome" }).click();
  await expect(stop.getByTestId("stop-outcome")).toContainText("Customer closed", {
    timeout: 15_000,
  });
  await expect(main(page).getByTestId("run-status")).toHaveText("Completed");

  await page.getByRole("link", { name: "Ready to dispatch" }).first().click();
  await expect(main(page).getByTestId("ready-order").filter({ hasText: "SO-00033" })).toBeVisible({
    timeout: 15_000,
  });
});

test("a planned run is cancelled with a reason and its order is ready again", async ({ page }) => {
  await signInAs(page, "Peter Mwangi", "/dispatch");
  await main(page).getByRole("checkbox", { name: "Add SO-00032 to the run" }).check({
    timeout: 15_000,
  });
  await main(page).getByLabel("Vehicle").fill("KDB 221C");
  await main(page).getByLabel("Driver").fill("Joseph Otieno");
  await main(page).getByRole("button", { name: "Plan the run" }).click();
  await expect(main(page).getByTestId("run-status")).toHaveText("Planned", { timeout: 15_000 });

  await main(page).getByRole("button", { name: "Cancel run" }).click();
  const form = main(page).getByRole("form", { name: "Cancel the run" });
  await expect(form.getByRole("button", { name: "Cancel the run" })).toBeDisabled();
  await form.getByLabel("Why is the run not going out?").fill("Vehicle broke down");
  await form.getByRole("button", { name: "Cancel the run" }).click();
  await expect(main(page).getByTestId("run-status")).toHaveText("Cancelled", { timeout: 15_000 });

  await page.getByRole("link", { name: "Ready to dispatch" }).first().click();
  await expect(main(page).getByTestId("ready-order").filter({ hasText: "SO-00032" })).toBeVisible({
    timeout: 15_000,
  });
});
