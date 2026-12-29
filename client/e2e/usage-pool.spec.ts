import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

test.describe("pool usage (ccflare)", () => {
  test("UC-accounts-7: the header shows one row per engine with today, the week and what the shared pool has left, no bar, no account names", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await start(page);
    await post(page, "/dev/usage", { model: "pool" });
    await page.reload();
    const meter = page.locator("#upool");
    await expect(meter).toHaveText(/Today\s*38\.0%\s*0\.0%\s*0\.0%\s*Week\s*115\.0%\s*34\.6%\s*0\.0%\s*Pool\s*390%\s*0%\s*97%/);
    await expect(meter.locator('[data-col="today"] .edot')).toHaveCount(3);
    await expect(meter.locator(".edot")).toHaveCount(3);
    expect(await meter.locator(".edot").evaluateAll((l) => l.map((e) => e.getAttribute("title")))).toEqual(["Claude", "OpenAI", "Gemini"]);
    await expect(meter.locator(".ub")).toHaveCount(0);
    await expect(meter).toHaveAttribute("aria-label", /Claude, this conversation: today 38\.0%.*week since Monday 115\.0%.*shared pool 390% left, green\. OpenAI: today 0\.0%.*0% left, amber.*\. Gemini: .*97% left, green\./);
    await expect(meter).toHaveAttribute("data-family", "claude");
    await expect(meter).toHaveAttribute("data-status", "green");
    await expect(meter.locator(".erow.on")).toHaveCount(3);
    await expect(meter.locator(".erow.on").first()).toHaveAttribute("data-family", "claude");
    await expect(meter.locator('[data-col="pool"] .uv.red')).toHaveText("0%");
    await expect(page.locator("#umeter .ua")).toHaveCount(1);
    for (const width of [768, 1024, 1280, 1440, 1920, 2560]) {
      await page.setViewportSize({ width, height: 900 });
      expect((await page.locator("#top").boundingBox())!.height).toBe(64);
      expect((await meter.boundingBox())!.width).toBeLessThan(320);
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await meter.hover();
    await expect(page.locator("#utip .ur")).toHaveText([
      /All engines\s*today 38\.0% · week 149\.6% of an account/,
      /Today, Claude\s*38\.0% of an account · 4\.10 € excl. tax/,
      /This week \(since Monday\)\s*115\.0% of an account · 13\.03 € excl. tax/,
      /Last 7 days\s*210\.0%/,
      /Pool, Claude\s*390% left, 100% is one account's week · 5 of 7 accounts serving · lasts until reset/,
      /Pool, OpenAI\s*0% left, 100% is one account's week .* runs dry around/,
      /Pool, Gemini\s*97% left, 100% is one account's week .* lasts until reset/,
      /Your caps\s*none/,
    ]);
  });

  test("UC-accounts-8: a red pool says why in the tooltip", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await start(page);
    await post(page, "/dev/usage", { model: "pool", claude: { status: "red", why: "your cap weekly is at 92.0%", caps: [{ name: "weekly", used_pct: 92, resets_at: null }] } });
    await page.reload();
    await expect(page.locator("#upool")).toHaveAttribute("data-status", "red");
    await page.locator("#upool").hover();
    await expect(page.locator("#utipNote")).toHaveText("your cap weekly is at 92.0%");
    await expect(page.locator("#utip .ur").last()).toHaveText(/Your caps\s*weekly 92\.0% used/);
  });

  test("UC-accounts-11: on the phone a plan with no reading yet leaves the strip empty, and a tap says why", async ({ page, isMobile }) => {
    test.skip(!isMobile, "phone only");
    await start(page);
    const strip = page.locator("#ustrip");
    for (const unread of [false, true]) {
      await post(page, "/dev/usage", { model: "tokens", unread });
      await page.reload();
      await expect(strip.locator(".ub")).toHaveCount(unread ? 0 : 2);
      await expect(strip).toHaveText("");
      expect((await strip.boundingBox())!.height).toBe(6);
    }
    await strip.click();
    await expect(page.locator("#utip")).toContainText("no reading yet");
  });

  test("UC-accounts-9: on the phone the strip stays on one line with engine dots, a tap opens the grid with the names", async ({ page, isMobile }) => {
    test.skip(!isMobile, "phone only");
    await start(page);
    await post(page, "/dev/usage", { model: "pool" });
    await page.reload();
    const strip = page.locator("#ustrip.upool");
    await expect(strip).toHaveText(/^Today\s*38\.0%\s*390%\s*0%\s*97%$/);
    await expect(strip.locator(".edot")).toHaveCount(4);
    await expect(strip.locator(".ub")).toHaveCount(0);
    for (const width of [360, 390, 430]) {
      await page.setViewportSize({ width, height: 852 });
      expect(await strip.evaluate((e) => e.scrollWidth - e.clientWidth)).toBe(0);
      expect((await strip.boundingBox())!.height).toBeLessThan(30);
      const last = (await strip.locator(".ufam").last().boundingBox())!;
      expect(last.x + last.width).toBeLessThanOrEqual(width);
    }
    await expect(strip).toHaveAttribute("data-status", "green");
    await page.setViewportSize({ width: 360, height: 852 });
    await strip.click();
    await expect(page.locator("#utip .unames .erow")).toHaveText(["Claude", "OpenAI", "Gemini"]);
    await expect(page.locator("#utip .ugrid")).toHaveText(/Today\s*38\.0%.*Week\s*115\.0%.*Pool\s*390%\s*0%\s*97%/);
    await expect(page.locator("#utip .ur").first()).toHaveText(/All engines\s*today 38\.0%/);
    const tip = (await page.locator("#utip").boundingBox())!;
    expect(tip.x + tip.width).toBeLessThanOrEqual(360);
  });

  test("UC-stats-1: the Stats page follows the family tab: its days split by topic, the pool, its topics with model bars", async ({ page }) => {
    await start(page);
    await post(page, "/dev/usage", { model: "pool" });
    await page.reload();
    await page.locator("#statsBtn").click();
    await expect(page.locator("#statsSeg button")).toHaveText(["Claude", "OpenAI", "Gemini"]);
    await expect(page.locator('#statsSeg [data-group="claude"]')).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#weekCard")).toContainText("115.0%");
    await expect(page.locator("#weekCard")).toContainText("since Monday");
    await expect(page.locator("#weekCard")).toContainText("Today 38.0%");
    await expect(page.locator("#dayTable .shead")).toContainText("Last 7 days");
    await expect(page.locator("#dayTable .dday")).toHaveCount(7);
    await expect(page.locator("#dayTable .dday").last().locator(".dtopics")).toContainText(/garden-app 11\.4%.*Outside Nier/);
    await expect(page.locator("#dayTable .dday").nth(3).locator(".dtopics")).toHaveCount(0);
    await expect(page.locator("#poolCard")).toContainText("5 of 7 accounts serving · lasts until reset");
    await expect(page.locator("#topicNote")).toHaveText("Claude, since Monday, 11 conversations");
    const rows = page.locator("#topicTable .srow:not(.shead):not(.outside):not(.total)");
    await expect(rows).toHaveCount(5);
    await expect(rows.first().locator(".split i")).toHaveCount(3);
    await expect(page.locator("#modelLegend")).toHaveText(/Opus.*Sonnet.*Haiku/);
    await expect(page.locator('[data-outside="Outside Nier"] .num')).toHaveText("86.4");
    await expect(page.locator('[data-outside="Outside Nier"] .eur')).toHaveText("1.13");
    await expect(page.locator("#topicTable .total .num")).toHaveText("115.0");
    await expect(page.locator("#topicTable .total .eur").first()).toHaveText("13.03");
    await page.locator('#statsSeg [data-group="codex"]').click();
    await expect(page.locator("#poolCard")).toHaveAttribute("data-status", "amber");
    await expect(page.locator("#poolCard")).toContainText("runs dry around");
    await expect(rows).toHaveCount(2);
    await expect(page.locator("#topicNote")).toHaveText("OpenAI, since Monday, 3 conversations");
    await expect(page.locator("#modelLegend")).toHaveText(/gpt-6\.2-astra.*gpt-6\.2-sol/);
    await expect(page.locator('[data-outside="Outside Nier"] .num')).toHaveText("8.0");
    await expect(page.locator('[data-outside="Outside Nier"] .eur')).toHaveText("3.55");
    await expect(page.locator("#topicTable .total .num")).toHaveText("34.6");
  });

  test("UC-stats-1: topic rows show plain bars first, then the model split fills in", async ({ page }) => {
    await start(page);
    await post(page, "/dev/usage", { model: "pool", pending: 2 });
    await page.locator("#statsBtn").click();
    const first = page.locator("#topicTable .srow:not(.shead):not(.outside):not(.total)").first();
    await expect(first.locator(".split i")).toHaveCount(1);
    await expect(page.locator("#modelLegend")).toHaveCount(0);
    await expect(first.locator(".split i")).toHaveCount(3, { timeout: 8000 });
    await expect(page.locator("#modelLegend")).toHaveText(/Opus.*Sonnet.*Haiku/);
  });
});
