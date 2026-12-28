import { expect, type Page, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const names = { 1: "photo-sorter", 2: "web-dashboard", 5: "garden-planner", 6: "recipe-box", 7: "trail-map" };

const boxes = (page: Page) =>
  page.locator(".slot[data-topic]").evaluateAll((slots) =>
    slots.map((s) => {
      const name = s.querySelector(".sl")!;
      const ring = s.querySelector(".spin")?.getBoundingClientRect();
      const text = name.getBoundingClientRect();
      const r = s.getBoundingClientRect();
      return { x: r.x, width: r.width, cut: name.scrollWidth > name.clientWidth, touches: !!ring && ring.left <= text.right && ring.top < text.bottom && ring.bottom > text.top };
    }),
  );

test("empty slots give up their width before a name is cut", async ({ page }, info) => {
  test.skip(info.project.name !== "desktop");
  await start(page);
  for (const [id, name] of Object.entries(names)) await post(page, "/dev/topic", { id: Number(id), name });
  await post(page, "/dev/slots-quiet", { slots: [1, 2, 5, 6, 7, ...Array(15).fill(null)] });
  await page.setViewportSize({ width: 1600, height: 800 });
  await page.reload();
  await expect(page.locator('.slot[data-topic="garden-planner"]')).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
  await expect.poll(async () => (await boxes(page)).filter((b) => b.cut || b.touches).length).toBe(0);

  const before = await boxes(page);
  await post(page, "/dev/bg", { thread_id: 9, running: 1 });
  await post(page, "/dev/bg", { thread_id: 6, running: 1 });
  await expect(page.locator(".slot .spin.bg").first()).toBeVisible();
  const after = await boxes(page);
  expect(after.map((b) => [b.x, b.width])).toEqual(before.map((b) => [b.x, b.width]));
  expect(after.filter((b) => b.cut || b.touches)).toEqual([]);
});

test("a waiting time shows next to a short name when there is room", async ({ page }, info) => {
  test.skip(info.project.name !== "desktop");
  await start(page);
  await page.setViewportSize({ width: 2200, height: 800 });
  await page.evaluate(() => document.fonts.ready);
  const hidden = () =>
    page.locator(".slotbar .slot[data-topic] .slr").evaluateAll((rows) =>
      rows.filter((r) => r.querySelector(".sa") && r.querySelector(".sa")!.getBoundingClientRect().top >= r.getBoundingClientRect().bottom - 1).length,
    );
  await expect(page.locator(".slotbar .slot .sa").first()).toBeVisible();
  await expect.poll(hidden).toBe(0);
  await page.locator("#slotbar").screenshot({ path: info.outputPath("wide.png") });
});

test("a finished task with a long title wraps onto two lines", async ({ page }, info) => {
  test.skip(info.project.name !== "desktop");
  await start(page);
  await openTopic(page, "nier");
  const text = "Rebuild the thumbnail index for every album imported before the new naming rule";
  await post(page, "/dev/tasks", { thread_id: 6, tasks: [{ id: "1", text, state: "done" }] });
  await page.locator("#agcol .tkdone summary").click();
  const lines = await page.locator("#agcol .tkdone .tkt").evaluate((el) => el.clientHeight / parseFloat(getComputedStyle(el).lineHeight));
  expect(Math.round(lines)).toBe(2);
});
