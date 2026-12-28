import { expect, test } from "@playwright/test";
import { isPhone, start } from "./helpers";

test("the dot of the phone bottom bar is whole, inside its slot", async ({ page }) => {
  await start(page);
  test.skip(!isPhone(page), "the bottom bar is the phone layout");
  const slot = page.locator(".slot[data-topic]").first();
  await expect(slot.locator(".ind .dot")).toBeVisible();
  for (const name of ["rabbit", "rabbit hutch", "rabbit hutch roof", "rabbit hutch roof and door"]) {
    await slot.locator(".sl").evaluate((el, n) => (el.textContent = n), name);
    const out = await slot.evaluate((el) => {
      const bar = el.parentElement!.getBoundingClientRect();
      const pill = el.getBoundingClientRect();
      const dot = el.querySelector(".ind .dot")!.getBoundingClientRect();
      const r = dot.width / 2;
      const [x, y] = [dot.left + r, dot.top + r];
      const radius = Math.min(pill.height, pill.width) / 2;
      const [dx, dy] = [Math.max(0, x - (pill.right - radius)), Math.max(0, pill.top + radius - y)];
      return { pastBar: Math.max(0, dot.right - bar.right), pastPill: Math.max(0, Math.hypot(dx, dy) + r - radius) };
    });
    expect(out, name).toEqual({ pastBar: 0, pastPill: 0 });
  }
});

test("the phone bottom bar goes from one margin to the other", async ({ page }) => {
  await start(page);
  test.skip(!isPhone(page), "the bottom bar is the phone layout");
  const free = await page.locator("#slotbar").evaluate((el) => document.documentElement.clientWidth - el.getBoundingClientRect().right);
  expect(free).toBe(8);
});
