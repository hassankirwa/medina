import { expect, test, type Page } from "@playwright/test";
import { expectNoHorizontalScroll, signInAs } from "./helpers";

// Warehouse (designs W1 board, W2 pick list, W3 packing check; plan `sales-delivery` step
// 3.1), in mock mode. Seeded at Nairobi HQ: SO-00037 confirmed with 1 box of paracetamol held
// on lot SYN-PA-2406 (to pick); SO-00034 picked one box short by Samuel Kamau (to pack, the
// other box backordered, a short-pick notice); SO-00032 packed for a plain customer (ready);
// SO-00033 on the road on DR-00002 since yesterday. Peter Mwangi works the Nairobi HQ
// warehouse. Every sign-in reloads the page and so the mock data: each test signs in once.

test.describe.configure({ timeout: 90_000 });
test.use({ navigationTimeout: 30_000 });

const main = (page: Page) => page.getByRole("main");
const stage = (page: Page, key: string) => main(page).getByTestId(`stage-${key}`);
const SO34 = "51000000-0000-4000-8000-000000000034"; // for the head of branch's sign-in

test("a picker makes a pick list, scans the held lot, and another person's pick is packed", async ({
  page,
}) => {
  await signInAs(page, "Peter Mwangi", "/warehouse");
  await expect(page.getByRole("heading", { level: 1, name: "Warehouse board" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(stage(page, "to_pick")).toContainText("1", { timeout: 15_000 });
  await expect(stage(page, "to_pack")).toContainText("1");
  await expect(stage(page, "ready")).toContainText("1");
  await expect(stage(page, "on_the_road")).toContainText("1");
  await expectNoHorizontalScroll(page);

  // W2: one list for SO-00037; the held lot is scanned (typed) and the box picked.
  await main(page).getByRole("checkbox", { name: "Pick SO-00037" }).check();
  await main(page).getByRole("button", { name: "Make a pick list (1)" }).click();
  await expect(page).toHaveURL(/\/warehouse\/pick-lists\//);
  await expect(page.getByRole("heading", { level: 1, name: "PL-00002" })).toBeVisible({
    timeout: 15_000,
  });
  const line = main(page).getByTestId("pick-line").first();
  await expect(line).toContainText("SYN-PA-2406");
  await line.getByLabel("Scan or type the lot").fill("syn-pa-2406");
  await expect(line.getByText("Held for this line.")).toBeVisible();
  await line.getByRole("button", { name: "Confirm pick" }).click();
  await expect(line).toContainText(/Took 1 box of lot SYN-PA-2406/, { timeout: 15_000 });
  await expectNoHorizontalScroll(page);

  // W3: the picker may not check their own pick (four eyes).
  await main(page)
    .getByTestId("list-order")
    .filter({ hasText: "SO-00037" })
    .getByRole("link", { name: "Check packing" })
    .click();
  await expect(
    page.getByRole("heading", { level: 1, name: /Packing check · SO-00037/ }),
  ).toBeVisible({
    timeout: 15_000,
  });
  await main(page).getByLabel("Counted for line 1").fill("1");
  await main(page).getByRole("button", { name: "Packed: counts match" }).click();
  await expect(main(page).getByText(/^You picked this order: another person checks/)).toBeVisible({
    timeout: 15_000,
  });

  // Samuel Kamau picked SO-00034 on PL-00001: Peter checks it. A wrong count is refused.
  await page.getByRole("link", { name: "Board", exact: true }).first().click();
  await main(page).getByRole("link", { name: "PL-00001" }).click();
  await main(page)
    .getByTestId("list-order")
    .filter({ hasText: "SO-00034" })
    .getByRole("link", { name: "Check packing" })
    .click();
  await expect(
    page.getByRole("heading", { level: 1, name: /Packing check · SO-00034/ }),
  ).toBeVisible({ timeout: 15_000 });
  await main(page).getByLabel("Counted for line 1").fill("2");
  await main(page).getByRole("button", { name: "Packed: counts match" }).click();
  await expect(main(page).getByRole("alert")).toBeVisible();
  await main(page).getByLabel("Counted for line 1").fill("1");
  await main(page).getByRole("button", { name: "Packed: counts match" }).click();
  await expect(main(page).getByTestId("last-pack")).toContainText("Packed by Peter Mwangi", {
    timeout: 15_000,
  });
  await expectNoHorizontalScroll(page);

  // Back on the board: SO-00037 waits for its check, SO-00034 is ready.
  await page.getByRole("link", { name: "Board", exact: true }).first().click();
  await expect(stage(page, "ready")).toContainText("2", { timeout: 15_000 });
  await expect(stage(page, "to_pick")).toContainText("0");
});

test("the head of branch, who never picks, opens the board and checks the packing", async ({
  page,
}) => {
  await signInAs(page, "Daniel Ouma", "/warehouse");
  await expect(stage(page, "to_pack")).toContainText("1", { timeout: 15_000 });
  await expect(main(page).getByRole("checkbox", { name: /^Pick SO-/ })).toHaveCount(0);
  await main(page).getByRole("link", { name: "PL-00001" }).click();
  await main(page)
    .getByTestId("list-order")
    .filter({ hasText: "SO-00034" })
    .getByRole("link", { name: "Check packing" })
    .click();
  await main(page).getByLabel("Counted for line 1").fill("1");
  await main(page).getByRole("button", { name: "Packed: counts match" }).click();
  await expect(main(page).getByTestId("last-pack")).toContainText("Packed by Daniel Ouma", {
    timeout: 15_000,
  });
  await expectNoHorizontalScroll(page);
});

test("the head of branch sees the short pick on the order and in My Tasks", async ({
  page,
  isMobile,
}) => {
  await signInAs(page, "Daniel Ouma", `/sales/orders/${SO34}`);
  await expect(page.getByRole("heading", { level: 1, name: "SO-00034" })).toBeVisible({
    timeout: 15_000,
  });
  // U5/U6: the stepper; "View order" shows the picked and dispatched columns.
  await expect(main(page).getByRole("list", { name: "Order progress" })).toContainText(
    "Dispatched",
  );
  await main(page).getByRole("button", { name: "View order" }).click();
  await expect(main(page).getByText("Picked", { exact: true }).first()).toBeVisible();
  await expect(main(page).getByText("Dispatched", { exact: true }).first()).toBeVisible();

  await page.goto("/tasks");
  const rows = main(page).getByTestId(isMobile ? "task-card" : "task-row");
  await expect(rows.filter({ hasText: "SO-00034 line 1" })).toContainText("1 box short", {
    timeout: 15_000,
  });
  const run = rows.filter({ hasText: "DR-00002" });
  await expect(run).toContainText("1 stop pending");
  await expect(run.getByRole("link").first()).toHaveAttribute("href", /\/dispatch\/runs\//);
});
