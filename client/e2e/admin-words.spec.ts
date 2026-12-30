import { expect, test } from "@playwright/test";
import { isPhone, openTopic, start } from "./helpers";

test("an administrator script of a Nier on Windows speaks of the administrator window, never of a password", async ({ page }) => {
  await page.route("**/api/topics*", async (route) => {
    const res = await route.fetch();
    const topics = await res.json();
    if (!Array.isArray(topics)) return route.fulfill({ response: res });
    await route.fulfill({ response: res, json: topics.map((t) => ({ ...t, folder: `C:/Users/u/.local/share/nier/topics/${t.id}` })) });
  });
  await start(page);
  await openTopic(page, "cobalt");
  const prompt = page.locator("#prompt");
  await expect(prompt.getByRole("button", { name: "Run as administrator" })).toBeVisible();
  await expect(prompt).toContainText("Windows asks first");
  await expect(prompt).not.toContainText("password");
  await openTopic(page, "camera");
  await page.locator(isPhone(page) ? "#needChip" : "#todoBtn").click();
  const row = page.locator('#rb .ri[data-id="5"]');
  await row.locator(".chevb").click();
  await row.getByRole("button", { name: "Run as administrator" }).click();
  await expect(row).toContainText("needs the Windows administrator window");
  await expect(row).not.toContainText("password");
});
