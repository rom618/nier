import { type Page, expect, test } from "@playwright/test";
import { isPhone, openTopic, post, start } from "./helpers";

const show = async (page: Page, name: string) => {
  await post(page, "/dev/usage", { case: name });
  await page.reload();
  await expect(page.locator(isPhone(page) ? "#ustrip" : "#uhead")).toBeVisible();
};

test.describe("account indicator", () => {
  const rows = (extra: Record<string, unknown>) =>
    Array.from({ length: 20 }, (_, i) => ({ thread_id: i + 1, account: "Sam Work", last_at: Date.now(), ...extra }));
  const serve = (page: Page, extra: Record<string, unknown> = {}) => page.route("**/api/accounts/threads", (route) => route.fulfill({ json: rows(extra) }));
  const box = (page: Page) => page.locator("#uhead .uacct");

  test("UC-accounts-1: the header gives what is left of the 5 hours of the account serving the open conversation, and names it", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await serve(page);
    await start(page);
    await expect(box(page)).toHaveCount(1);
    await expect(box(page)).toHaveAttribute("data-account", "Sam Work");
    await expect(box(page)).toHaveAttribute("data-active", "true");
    await expect(box(page)).toHaveText("Sam Work");
    await expect(page.locator("#uhead .ueng")).toHaveText("Claude88% left5 h8%");
    await box(page).hover();
    await expect(page.locator("#utip tr.on")).toHaveText(/^Sam Workthis conversation/);
    await expect(page.locator('#utip tr[data-account="Sam"]')).toHaveText(/Sam38%resets in 2h \d+m59%resets in 4d \d+h102%/);
    await expect(page.locator("#utip")).toContainText("The week left of 2 accounts, added up. 100% = one account's full week.");
    await expect(page.locator("#utip .uph em")).toHaveText("88% left of 200%");
    await expect(page.locator("#utip .uwhy")).toHaveText("the best account has used 62% of its 5 hours");
  });

  test("UC-accounts-2: no account known shows none, the figure stays", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await page.route("**/api/accounts/threads", (route) => route.fulfill({ json: [] }));
    await start(page);
    await expect(box(page)).toHaveCount(0);
    await expect(page.locator("#uhead .ueng .uv")).toHaveText("88% left");
  });

  test("UC-accounts-3: the account whose prompt cache is warm is framed, with how long is left", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await serve(page);
    await start(page);
    await expect(box(page)).toHaveAttribute("data-warm", "true");
    await box(page).hover();
    await expect(page.locator("#utip tr.on")).toContainText(/cache warm, \d min left/);
    await expect(page.locator("#utipNote")).toHaveCount(0);
  });

  test("UC-accounts-4: a cold cache frames nothing", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await serve(page);
    await start(page);
    await expect(box(page)).toHaveAttribute("data-warm", "true");
    for (let thread_id = 1; thread_id <= 20; thread_id++) await page.request.post("/dev/meta", { data: { thread_id, meta: { cache_warm: false } } });
    await expect(box(page)).toHaveAttribute("data-warm", "false");
    await box(page).hover();
    await expect(page.locator("#utipNote")).toHaveText("cache cold");
  });

  test("the next account is marked when the next message goes elsewhere, with the reason", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await serve(page, { next: "Sam", reason: "current_limited" });
    await start(page);
    await expect(box(page)).toHaveAttribute("data-next", "true");
    await expect(box(page).locator(".anext")).toHaveText("Sam");
    await box(page).hover();
    await expect(page.locator("#utipNote")).toContainText("Sam Work is at its limit: next message goes to Sam, cache starts cold");
  });

  test("nothing extra is shown when the next account is the current one", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await serve(page, { next: "Sam Work", reason: "sticky" });
    await start(page);
    await expect(box(page)).toHaveAttribute("data-next", "false");
    await expect(box(page).locator(".anext")).toHaveCount(0);
  });

  test("UC-accounts-14: the header keeps one width whatever the number of accounts, and a click opens Stats on the engine", async ({ page, isMobile }) => {
    test.skip(isMobile, "desktop header");
    await start(page);
    const figure = page.locator('#uhead .ueng[data-engine="claude"] .uv');
    const widths: number[] = [];
    for (const [name, said] of [["one", "62% left"], ["two", "100% left"], ["six", "310% left"], ["twelve", "740% left"]]) {
      await show(page, name);
      await expect(figure).toHaveText(said);
      await expect(page.locator("#uhead .uacct")).toHaveCount(name === "one" ? 0 : 1);
      widths.push((await page.locator("#uhead").boundingBox())!.width);
    }
    expect(Math.abs(widths[2] - widths[3])).toBeLessThan(2);
    await show(page, "engines");
    await expect(page.locator("#uhead .ueng")).toHaveCount(3);
    await expect(page.locator("#uhead .ueng.on")).toHaveAttribute("data-engine", "claude");
    await expect(page.locator("#uhead .ueng")).toHaveText(["Claude740% left5 h88%", "OpenAI99% left5 h100%", "Gemini97% left"]);
    for (const [width, bars, name] of [[1440, true, true], [1280, true, true], [1279, false, true], [1200, false, true], [1199, false, false], [768, false, false]] as const) {
      await page.setViewportSize({ width, height: 800 });
      expect((await page.locator("#top").boundingBox())!.height).toBe(64);
      for (const engine of ["claude", "codex"]) await expect(page.locator(`#uhead .ueng[data-engine="${engine}"] .u5h`)).toBeVisible({ visible: bars });
      await expect(page.locator("#uhead .aname")).toBeVisible({ visible: name });
      const gear = (await page.locator("#gear").boundingBox())!;
      expect(gear.x + gear.width).toBeLessThanOrEqual(width);
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.locator('#uhead .ueng[data-engine="codex"]').click();
    await expect(page.locator("#v-stats")).toBeVisible();
  });

  test("UC-accounts-15: with no account available the header and the conversation say it, and a message can still be sent", async ({ page }) => {
    await start(page);
    await show(page, "none");
    await openTopic(page, "editor");
    const top = page.locator(isPhone(page) ? "#ustrip .uv" : "#uhead .ueng .uv");
    await expect(top).toHaveText("no account");
    await expect(top).toHaveClass(/red/);
    await expect(page.locator("#noAccount")).toHaveText(/^No Claude account is available: Nova is signed out, Vega resets at .+\d/);
    await expect(page.locator("#send")).toBeEnabled();
    await page.locator("#msgbox").fill("still sent");
    await page.locator("#msgbox").press("Enter");
    await expect(page.locator("#msgbox")).toHaveValue("");
    await expect(page.locator("#thread")).toContainText("still sent");
    await (isPhone(page) ? page.locator("#ustrip").click() : page.locator("#uhead").hover());
    await expect(page.locator('#utip tr[data-account="Nova"]')).toContainText("signed out: run `claude auth login`");
    await expect(page.locator('#utip tr[data-account="Vega"]')).toContainText(/5-hour limit reached, resets .*\d/);
    await show(page, "empty");
    await expect(top).toHaveText("no account");
    await expect(page.locator("#noAccount")).toContainText("no account on the usage service: add one there or sign one in");
    await expect(page.locator("#toast")).not.toHaveClass(/show/);
    await show(page, "signed-out");
    await expect(top).toHaveText("signed out");
    await expect(top).toHaveClass(/red/);
    await expect(page.locator("#noAccount")).toHaveText("Claude is signed out: run `claude auth login`");
    await show(page, "limit");
    await expect(top).toHaveText("limit reached");
    await expect(top).toHaveClass(/red/);
    await expect(page.locator("#noAccount")).toHaveText(/^Claude's limit is reached, it resets at .*\d/);
    await (isPhone(page) ? page.locator("#ustrip").click() : page.locator("#uhead").hover());
    await expect(page.locator("#utip .uone")).toHaveText(/5-hour limit reached, resets .*\d/);
  });

  test("UC-accounts-15: an engine whose week is used up says 0% left in red", async ({ page }) => {
    await start(page);
    await show(page, "week-spent");
    const line = page.locator(isPhone(page) ? '#ustrip .ufam[data-engine="antigravity"]' : '#uhead .ueng[data-engine="antigravity"]');
    await expect(line).toHaveText("Gemini0% left");
    await expect(line.locator(".uv")).toHaveClass(/red/);
  });

  test("UC-accounts-16: an account that cannot serve among others is marked in the header and named in the hover", async ({ page }) => {
    await start(page);
    await show(page, "one-out");
    const mark = page.locator(`${isPhone(page) ? "#ustrip" : "#uhead"} .uoff`);
    await expect(mark).toHaveText("1 off");
    await expect(page.locator("#noAccount")).toHaveCount(0);
    await (isPhone(page) ? page.locator("#ustrip").click() : page.locator("#uhead").hover());
    await expect(page.locator('#utip tr[data-account="Rigel"]')).toHaveText(/^Rigelnot serving: /);
  });

  test("UC-accounts-17: on the phone each engine keeps its name and figure on one line, and a tap opens the hover until the next one", async ({ page, isMobile }) => {
    test.skip(!isMobile, "phone only");
    await start(page);
    await show(page, "engines");
    const strip = page.locator("#ustrip");
    await expect(strip.locator(".ufam")).toHaveCount(3);
    for (const width of [360, 390, 430]) {
      await page.setViewportSize({ width, height: 852 });
      expect(await strip.evaluate((e) => e.scrollWidth - e.clientWidth)).toBe(0);
      expect((await strip.boundingBox())!.height).toBeLessThan(30);
    }
    await page.setViewportSize({ width: 390, height: 852 });
    await strip.click();
    await expect(page.locator("#utip")).toBeVisible();
    await page.waitForTimeout(4500);
    await expect(page.locator("#utip")).toBeVisible();
    const tip = (await page.locator("#utip").boundingBox())!;
    expect(tip.x).toBeGreaterThanOrEqual(0);
    expect(tip.x + tip.width).toBeLessThanOrEqual(390);
    expect(tip.y + tip.height).toBeLessThanOrEqual(852);
    await page.locator('#utip [data-engine="antigravity"]').scrollIntoViewIfNeeded();
    await expect(page.locator('#utip [data-engine="antigravity"]')).toBeInViewport();
    await page.locator("#crumb").click({ force: true });
    await expect(page.locator("#utip")).toHaveCount(0);
    await show(page, "signed-out");
    await expect(strip).toHaveText(/Claude:\s*signed out/);
  });
});
