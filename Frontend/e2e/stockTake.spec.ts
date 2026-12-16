import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Stock take (plan `stock-take`) in mock mode. Seeded at Nairobi HQ: SC-MAIN-000001 posted,
// 000002 cancelled, 000003 waiting for review (counted and submitted by Peter, a line short
// of reserved stock), 000004 counting and frozen. The mock keeps counts in session storage,
// so a count passes from its counter to its reviewer when the persona changes.

/** Acts as another persona on the same tab (the counts survive the page load). */
async function actAs(page: Page, persona: string, path: string) {
  await page.evaluate((id) => window.sessionStorage.setItem("medina.mock.persona", id), persona);
  await page.goto(path);
}

const progress = (page: Page) => page.getByRole("region", { name: "Progress" });

async function count(page: Page, line: number, quantity: string, unit?: string) {
  const form = page.getByRole("form", { name: `Count line ${line}` });
  if (!(await form.isVisible())) {
    await page
      .getByRole("button", { name: new RegExp(`^(Count|Change count) line ${line}$`) })
      .click();
  }
  if (quantity === "none") {
    await form.getByRole("button", { name: "None found" }).click();
  } else {
    await form.getByLabel("Quantity counted").fill(quantity);
    if (unit) await form.getByLabel("Unit").selectOption(unit);
    await form.getByRole("button", { name: "Save count" }).click();
  }
  await expect(form).toBeHidden();
}

test("start, count, submit, review, recount and approve a count", async ({ page }) => {
  test.slow();
  // Peter counts shelf A1 (he counts blind: count.post only).
  await signInAs(page, "Peter Mwangi", "/inventory/stock-take");
  await page.getByRole("link", { name: "Start count" }).click();
  await expect(page.getByLabel(/Freeze this stock/)).toBeChecked();
  await page.getByLabel("Part of the branch").check();
  await page.getByLabel(/MAIN\.A1/).check();
  await page.getByRole("button", { name: "Start count" }).click();
  await expect(page.getByRole("heading", { level: 1, name: /SC-MAIN-000005/ })).toBeVisible();
  const url = page.url();
  await expect(progress(page)).toContainText("0 of 4 lines counted");
  await expect(page.getByRole("note")).toContainText("frozen while it is counted");
  await expect(page.getByRole("button", { name: "Submit for review" })).toBeDisabled();
  await expectNoHorizontalScroll(page);

  // Scan a lot: its line opens; each save opens the next line without a count.
  await page.getByLabel(/Scan or type a lot/).fill("syn-pa-2406");
  await page.getByLabel(/Scan or type a lot/).press("Enter");
  await expect(page.getByRole("status")).toContainText("Lot SYN-PA-2406: line 1");
  await count(page, 1, "890");
  await count(page, 2, "15", "box");
  await count(page, 3, "none");
  await count(page, 4, "200");
  await expect(progress(page)).toContainText("4 of 4 lines counted");
  await expect(page.getByText(/Expected/)).toHaveCount(0);
  await page.getByRole("button", { name: "Submit for review" }).click();
  await expect(page.getByText(/A reviewer now checks the differences/)).toBeVisible();

  // Daniel reviews: expected against counted; line 1 goes back for a recount.
  await actAs(page, "headmain", url);
  await expect(page.getByRole("list", { name: "Review figures" })).toContainText(
    "2 of 4 lines differ",
  );
  await page.getByRole("checkbox", { name: "Choose line 1 for recount" }).check();
  await expect(page.getByText(/counted by Peter Mwangi/)).toBeVisible();
  await expectNoHorizontalScroll(page);
  await page.getByRole("button", { name: "Send for recount (1)" }).click();
  await expect(progress(page)).toContainText("3 of 4 lines counted");

  // Peter recounts it, warned that he counted it last time, and submits again.
  await actAs(page, "warehouse", url);
  await page.getByRole("button", { name: "Count line 1" }).click();
  await expect(page.getByText("You counted this line last time.", { exact: false })).toBeVisible();
  await count(page, 1, "896");
  await page.getByRole("button", { name: "Submit for review" }).click();
  await expect(page.getByText(/A reviewer now checks the differences/)).toBeVisible();

  // Daniel approves with one reason for the remaining difference.
  await actAs(page, "headmain", url);
  await expect(
    page.getByText("Recounted by the same person").filter({ visible: true }).first(),
  ).toBeVisible();
  await page.getByRole("button", { name: "Approve and post" }).click();
  const dialog = page.getByRole("dialog", { name: /Approve SC-MAIN-000005/ });
  await dialog.getByRole("button", { name: "Approve and post" }).click();
  await expect(dialog.getByText(/Every line with a difference needs a reason/)).toBeVisible();
  await dialog.getByLabel("Reason for all differences").fill("Expired strips thrown away");
  await dialog.getByRole("button", { name: "Approve and post" }).click();
  await expect(page.locator(".chip", { hasText: "Posted" })).toBeVisible();
  await expect(page.getByText(/Approved by Daniel Ouma/)).toBeVisible();

  // The posting is in Movements, linked back to the count.
  await page.getByRole("link", { name: /See the stock movements/ }).click();
  await expect(page.getByRole("combobox", { name: "Kind" })).toHaveValue("count");
  const feed = page.getByRole("region", { name: "Movements" });
  await expect(feed).toContainText("Stock count");
  await expect(feed).toContainText("SC-MAIN-000005");
});

test("counters count blind and wait while a count is reviewed", async ({ page }) => {
  await signInAs(page, "Peter Mwangi", "/inventory/stock-take?status=submitted");
  await page
    .getByRole("link", { name: /SC-MAIN-000003/ })
    .first()
    .click();
  await expect(page.getByRole("heading", { level: 1, name: /SC-MAIN-000003/ })).toBeVisible();
  await expect(page.getByText(/A reviewer now checks the differences/)).toBeVisible();
  await expect(page.getByText(/Expected/)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Approve and post" })).toHaveCount(0);
  await expect(page.getByRole("checkbox")).toHaveCount(0);
  await expectNoHorizontalScroll(page);
});

test("a reviewer sees value and is refused while stock is short of reservations", async ({
  page,
}) => {
  await signInAs(page, "Grace Wanjiku", "/inventory/stock-take?status=submitted");
  await page
    .getByRole("link", { name: /SC-MAIN-000003/ })
    .first()
    .click();
  await expect(page.getByRole("list", { name: "Review figures" })).toContainText("Net value");
  await page.getByRole("button", { name: "Short of reserved stock" }).click();
  await expect(
    page.getByText("50 short of reserved").filter({ visible: true }).first(),
  ).toBeVisible();
  await page.getByRole("button", { name: "Approve and post" }).click();
  const dialog = page.getByRole("dialog", { name: /Approve SC-MAIN-000003/ });
  await dialog.getByLabel("Reason for all differences").fill("Counted twice");
  await dialog.getByRole("button", { name: "Approve and post" }).click();
  await expect(dialog.getByText(/reserved for customer orders/).first()).toBeVisible();
  await expect(dialog).toContainText("SO-00012");
});

for (const width of [375, 1280]) {
  test(`list, count and review fit at ${width}px`, async ({ page }, info) => {
    test.skip(info.project.name !== "desktop", "one browser is enough for the two widths");
    await page.setViewportSize({ width, height: width < 500 ? 812 : 900 });
    const phone = width < 768;
    await signInAs(page, "Daniel Ouma", "/inventory/stock-take");
    // Cards on a phone, a table on wide screens.
    await expect(page.getByRole("table", { name: "Stock counts, newest first" })).toBeVisible({
      visible: !phone,
    });
    await expect(page.getByRole("link", { name: /SC-MAIN-000003/ })).toBeVisible();
    await expectNoHorizontalScroll(page);

    await page.getByRole("link", { name: /SC-MAIN-000004/ }).click();
    await expect(page.getByRole("list", { name: "Count lines" })).toBeVisible();
    await expectNoHorizontalScroll(page);

    await page.goBack();
    await page.getByRole("link", { name: /SC-MAIN-000003/ }).click();
    await expect(page.getByRole("table", { name: /expected, counted and difference/ })).toBeVisible(
      { visible: !phone },
    );
    await expect(page.getByRole("checkbox", { name: "Choose line 3 for recount" })).toBeVisible();
    await expectNoHorizontalScroll(page);
  });
}
