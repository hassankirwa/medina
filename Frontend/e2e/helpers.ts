import { expect, type Page } from "@playwright/test";

/** Sign in through the mock persona picker (mock mode only). */
export async function signInAs(page: Page, name: string, path = "/workspace") {
  await page.goto(path);
  await page.getByRole("button", { name: new RegExp(name) }).click();
}

/** No sideways page scroll at any size (FRONTEND_PLAN §2.5). */
export async function expectNoHorizontalScroll(page: Page) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);
}
