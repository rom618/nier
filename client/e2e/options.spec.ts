import { type Page, expect, test } from "@playwright/test";
import { isPhone, start } from "./helpers";

type Setup = { all?: object; each?: Record<string, object>; failRead?: boolean; failSave?: boolean };

const set = (page: Page, data: Setup) => page.request.post("/dev/options", { data });
const state = async (page: Page) => (await (await set(page, {})).json()) as { saved: { id: string; body: { ticked?: boolean } }[]; options: { id: string; ticked: boolean | null; shown: boolean }[] };
const form = (page: Page) => page.locator("#options");
const row = (page: Page, id: string) => page.locator(`#options [data-option="${id}"]`);

async function open(page: Page, setup: Setup) {
  await start(page);
  await set(page, setup);
  await page.reload();
  await expect(form(page).locator("[data-option]").first()).toBeVisible();
}

async function nothingNew(page: Page) {
  const read = page.waitForResponse((r) => r.url().endsWith("/api/options"));
  await page.reload();
  await read;
  await expect(form(page)).toHaveCount(0);
}

test.describe("start-up options", () => {
  test("UC-options-1: first start shows every option at its real state, nothing marked new, and confirming asks no more", async ({ page }) => {
    await open(page, { all: { shown: false } });
    await expect(page.locator("#optTitle")).toHaveText("Choose your options");
    await expect(form(page).locator("[data-option]")).toHaveCount(8);
    await expect(form(page).locator(".optnew")).toHaveCount(0);
    await expect(row(page, "codex")).toHaveAttribute("aria-checked", "true");
    await expect(row(page, "antigravity")).toHaveAttribute("aria-checked", "false");
    await expect(page.locator("#optSum")).toHaveText("Nothing changes.");
    await row(page, "codex").click();
    await row(page, "antigravity").click();
    await expect(page.locator("#optSum")).toHaveText("Adds: Antigravity. Removes: Codex.");
    await page.locator("#optApply").click();
    await expect(form(page)).toHaveCount(0);
    const after = await state(page);
    expect(after.options.every((o) => o.shown)).toBe(true);
    expect(after.saved.find((s) => s.id === "codex")?.body).toEqual({ ticked: false });
    expect(after.saved.find((s) => s.id === "usage")?.body).toEqual({});
    await nothingNew(page);
  });

  test("UC-options-2: at an update only the new option is marked, on top, and the others keep their choice", async ({ page }) => {
    await open(page, { each: { warming: { shown: false }, codex: { ticked: false } } });
    await expect(page.locator("#optTitle")).toHaveText("New options");
    await expect(form(page).locator(".optnew")).toHaveCount(1);
    await expect(form(page).locator("[data-option]").first()).toHaveAttribute("data-option", "warming");
    await expect(form(page).locator(".seth").first()).toHaveText("New");
    await expect(row(page, "codex")).toHaveAttribute("aria-checked", "false");
    await page.locator("#optApply").click();
    await expect(form(page)).toHaveCount(0);
    expect((await state(page)).saved).toEqual([{ id: "warming", body: { ticked: true } }]);
  });

  test("UC-options-3: nothing new, no form", async ({ page }) => {
    await start(page);
    await nothingNew(page);
  });

  test("UC-options-4: Cancel, Escape and q change nothing, and the form comes back at the next start", async ({ page }) => {
    await open(page, { all: { shown: false } });
    for (const leave of [() => page.locator("#optLeave").click(), () => page.keyboard.press("Escape"), () => page.keyboard.press("q")]) {
      await row(page, "codex").click();
      await leave();
      await expect(form(page)).toHaveCount(0);
      await page.reload();
      await expect(row(page, "codex")).toHaveAttribute("aria-checked", "true");
    }
    const after = await state(page);
    expect(after.saved).toEqual([]);
    expect(after.options.some((o) => o.shown)).toBe(false);
  });

  test("UC-options-5: the keyboard alone ticks, sets all, none or the defaults, and confirms", async ({ page }) => {
    await open(page, { all: { shown: false }, each: { antigravity: { default: true } } });
    await expect(row(page, "auto-items")).toBeFocused();
    await expect(page.locator("#optWhy")).toHaveText("What a reply asks of you is added to your list");
    await page.keyboard.press("ArrowDown");
    await expect(row(page, "codex")).toBeFocused();
    await expect(page.locator("#optWhy")).toHaveText("Run conversations with Codex");
    await page.keyboard.press("Space");
    await expect(row(page, "codex")).toHaveAttribute("aria-checked", "false");
    await page.keyboard.press("Enter");
    await expect(row(page, "codex")).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("n");
    await expect(form(page).locator('[aria-checked="true"]:not([aria-disabled])')).toHaveCount(0);
    await expect(row(page, "usage")).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("a");
    await expect(row(page, "pi")).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("d");
    await expect(row(page, "antigravity")).toHaveAttribute("aria-checked", "true");
    await expect(row(page, "pi")).toHaveAttribute("aria-checked", "false");
    await page.keyboard.press("t");
    await page.keyboard.press("g");
    await expect(page.locator(".modal")).toHaveCount(0);
    await page.keyboard.press("i");
    await expect(form(page)).toHaveCount(0);
    expect((await state(page)).options.find((o) => o.id === "antigravity")?.ticked).toBe(true);
  });

  test("UC-options-6: a server error keeps the form and its choices, and a second try saves them", async ({ page }) => {
    await open(page, { all: { shown: false }, failSave: true });
    await row(page, "codex").click();
    await page.locator("#optApply").click();
    await expect(page.locator("#optErr")).toHaveText("Could not save: the database is busy");
    await expect(row(page, "codex")).toHaveAttribute("aria-checked", "false");
    await set(page, { failSave: false });
    await page.locator("#optApply").click();
    await expect(form(page)).toHaveCount(0);
    expect((await state(page)).options.find((o) => o.id === "codex")?.ticked).toBe(false);
  });

  test("UC-options-7: Settings opens the same list, and a failed read can be retried", async ({ page }) => {
    await start(page);
    await page.locator("#gear").click();
    await set(page, { failRead: true });
    await page.locator("#optionsBtn").click();
    await expect(page.locator("#optErr")).toHaveText("Could not read the options: the database is busy");
    await expect(page.locator("#optApply")).toHaveCount(0);
    await set(page, { failRead: false });
    await page.locator("#optRetry").click();
    await expect(page.locator("#optTitle")).toHaveText("Options");
    await row(page, "warming").click();
    await page.locator("#optApply").click();
    await expect(form(page)).toHaveCount(0);
    await expect(page.locator("#v-settings")).toBeVisible();
    expect((await state(page)).saved).toEqual([{ id: "warming", body: { ticked: false } }]);
    await page.locator("#optionsBtn").focus();
    await page.keyboard.press("Enter");
    await expect(row(page, "warming")).toHaveAttribute("aria-checked", "false");
    await page.keyboard.press("Escape");
    await expect(page.locator("#optionsBtn")).toBeFocused();
    await expect(page.locator("#v-settings")).toBeVisible();
  });

  test("UC-options-8: a switch that is not connected, or cannot run here, shows the real state and cannot be ticked", async ({ page }) => {
    await open(page, { all: { shown: false }, each: { codex: { ticked: false, unavailable: "Windows runs Claude Code only" } } });
    for (const [id, tag, checked] of [["usage", "not yet", "true"], ["codex", "not here", "false"], ["notifications", "desktop app only", "false"]]) {
      await expect(row(page, id)).toHaveAttribute("aria-disabled", "true");
      await expect(row(page, id).locator(".tag")).toHaveText(tag);
      await row(page, id).click({ force: true });
      await expect(row(page, id)).toHaveAttribute("aria-checked", checked);
    }
    await expect(page.locator("#optWhy")).toContainText("Choose it in the desktop app");
  });

  test("UC-options-9: the form fills the window, its buttons stay in view and nothing scrolls sideways", async ({ page }) => {
    await open(page, { all: { shown: false } });
    const view = page.viewportSize()!;
    const box = (await form(page).boundingBox())!;
    expect([box.width, box.height]).toEqual([view.width, view.height]);
    await expect(page.locator("#optApply")).toBeInViewport({ ratio: 1 });
    await expect(page.locator("#optLeave")).toBeInViewport({ ratio: 1 });
    expect((await page.locator("#optLeave").boundingBox())!.y).toBe((await page.locator("#optApply").boundingBox())!.y);
    expect(await page.evaluate(() => document.querySelector("#options .page")!.scrollWidth <= document.querySelector("#options .page")!.clientWidth)).toBe(true);
    if (isPhone(page)) {
      await expect(page.locator(".optkeys")).toBeHidden();
      await row(page, "warming").tap();
      await expect(row(page, "warming")).toHaveAttribute("aria-checked", "false");
      await expect(page.locator("#optWhy")).toContainText("Keeps a paused conversation ready");
    }
  });

  test("UC-options-10: a mirror never offers the form", async ({ page }) => {
    await start(page, { me: { read_only: true, mirror: true } });
    await set(page, { all: { shown: false } });
    await page.reload();
    await expect(page.locator("#mirrorBanner")).toBeVisible();
    await page.locator("#gear").click();
    await expect(page.locator("#v-settings")).toBeVisible();
    await expect(page.locator("#optionsBtn")).toHaveCount(0);
    await expect(form(page)).toHaveCount(0);
  });
});
