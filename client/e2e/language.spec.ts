import { expect, type Page, test } from "@playwright/test";
import { openTopic, start } from "./helpers";

const clients = async (page: Page) => ((await (await page.request.get("/dev/clients")).json()) as { count: number }).count;
const row = (page: Page) => page.locator("#v-settings .setrow", { has: page.locator("#setLanguage") }).locator(".setl b");

test.describe("language", () => {
  test.skip(!!process.env.NIER_WALK, "the walk replaces the French file");
  test("UC-language-1: Settings changes the language at once, the draft and the open stream stay, a reload keeps the choice", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await page.locator("#msgbox").fill("half a sentence");
    const open = await clients(page);
    await page.locator("#gear").click();
    await expect(row(page)).toHaveText("Language");
    await page.locator('#setLanguage [data-v="fr"]').click();
    await expect(row(page)).toHaveText("Langue");
    await expect(page.locator("html")).toHaveAttribute("lang", "fr");
    expect(await clients(page)).toBe(open);
    await page.locator("#gear").click();
    await expect(page.locator("#msgbox")).toHaveValue("half a sentence");
    await page.reload();
    await expect(page.locator("html")).toHaveAttribute("lang", "fr");
    await page.locator("#gear").click();
    await expect(row(page)).toHaveText("Langue");
    await page.locator('#setLanguage [data-v="en"]').click();
    await expect(row(page)).toHaveText("Language");
    await page.locator('#setLanguage [data-v="auto"]').click();
    await expect(row(page)).toHaveText("Language");
    await expect(page.locator("html")).toHaveAttribute("lang", "en");
  });

  for (const [computer, lang] of [["fr-FR", "fr"], ["de-DE", "en"]]) {
    test.describe(computer, () => {
      test.use({ locale: computer });

      test(`UC-language-2: a ${computer} computer starts in ${lang}`, async ({ page }) => {
        await start(page);
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await page.locator("#gear").click();
        await expect(row(page)).toHaveText(lang === "fr" ? "Langue" : "Language");
      });
    });
  }
});
