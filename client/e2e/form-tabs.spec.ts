import { expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const SHOTS = "test-results/shots";
const QS = [
  "Question about the photo import: half of the pictures carry two dates. Should the camera date win here?",
  "The seed catalogue lists tomatoes twice. Should I merge both entries into a single one?",
  "Two recipes for onion soup differ only by the oven time. Which one should stay in the weekly menu?",
  "The trail map has no legend yet. Shall I add one under the title?",
  "Your chess notes mix two ways of writing moves. Do I convert them all to the short one?",
  "Sixth question about the colours of the weekly charts?",
  "Seventh question about the order of the albums?",
  "Eighth question about the title of the page?",
];
const questions = (n: number) => QS.slice(0, n).map((question) => ({ question, header: "Question", options: [{ label: "Yes" }, { label: "No" }] }));

for (const n of [2, 5, 8]) {
  test(`form tabs with ${n} questions`, async ({ page }, info) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/item", { topic_id: 5, item: { kind: "question", text: "Questions", short: "questions", choices: [], allow_other: true, questions: questions(n) } });
    const prompt = page.locator("#prompt");
    await expect(prompt).toBeVisible();
    const nav = prompt.locator(".prnav2");
    await expect(nav).toBeVisible();
    const box = (await prompt.boundingBox())!;
    for (const b of await nav.locator("button").all()) {
      const r = (await b.boundingBox())!;
      expect(r.x + r.width).toBeLessThanOrEqual(box.x + box.width + 1);
      expect(await b.evaluate((e) => e.scrollWidth <= e.clientWidth + 1)).toBe(true);
    }
    if (n > 6) {
      await expect(prompt.locator(".pdrop")).toContainText(`1/${n}`);
      await prompt.locator(".pdsel").selectOption(String(n - 1));
      await expect(prompt.locator(".pdrop")).toContainText(`${n}/${n}`);
    } else {
      const tabs = prompt.locator(".ptabs .ptab");
      await expect(tabs).toHaveCount(n);
      const texts = await tabs.allTextContents();
      expect(new Set(texts).size).toBe(n);
      await expect(tabs.first()).toHaveAttribute("title", QS[0]);
      await page.keyboard.press("Tab");
      await expect(prompt.locator(".ptab.on")).toContainText("2");
    }
    await page.screenshot({ path: `${SHOTS}/${n}-${info.project.name}.png` });
  });
}

test("free text on the first question, then Enter: the next question's choices have the focus, not its text field", async ({ page }) => {
  await start(page);
  await openTopic(page, "nier");
  await post(page, "/dev/item", { topic_id: 5, item: { kind: "question", text: "Questions", short: "questions", choices: [], allow_other: true, questions: questions(2) } });
  const prompt = page.locator("#prompt");
  await expect(prompt).toBeVisible();
  await prompt.locator(".pfin").first().click();
  await page.keyboard.type("my own answer");
  await page.keyboard.press("Enter");
  await expect(prompt.locator(".ptab.on")).toContainText("2");
  expect(await page.evaluate(() => document.activeElement?.classList.contains("pfin") ?? false)).toBe(false);
});

test("a single-answer question shows round markers and says One answer; a multi-answer one shows boxes and says Several answers", async ({ page }) => {
  await start(page);
  await openTopic(page, "nier");
  await post(page, "/dev/item", { topic_id: 5, item: { kind: "question", text: "Questions", short: "questions", choices: [], allow_other: true, questions: [{ question: "Which one?", header: "One", options: [{ label: "A" }, { label: "B" }] }, { question: "Which ones?", header: "Many", multiSelect: true, options: [{ label: "C" }, { label: "D" }] }] } });
  const prompt = page.locator("#prompt");
  await expect(prompt.locator(".prhint")).toHaveText("One answer");
  await expect(prompt.locator(".opt .rd")).toHaveCount(2);
  await page.keyboard.press("Tab");
  await expect(prompt.locator(".prhint")).toHaveText("Several answers");
  await expect(prompt.locator(".opt .cb")).toHaveCount(2);
});
