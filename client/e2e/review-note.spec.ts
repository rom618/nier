import { type Page, expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const DB = { question: "Which database?", header: "Database", options: [{ label: "SQLite" }, { label: "Postgres" }] };
const EXTRAS = { question: "Which extras?", header: "Extras", options: [{ label: "Auth" }, { label: "Logs" }] };
const FORM = { kind: "question", text: "Questions", short: "questions", choices: [], allow_other: true, questions: [DB, EXTRAS] };
const own = (text: string) => ({ kind: "question", text, short: text, choices: [{ id: "yes", label: "Yes" }], allow_other: true });

async function answersOf(page: Page) {
  const st = (await (await page.request.get("/dev/state")).json()) as { answers: { note: string | null; also?: string; has_answers: boolean }[] };
  return st.answers;
}

async function open(page: Page, ...items: unknown[]) {
  await start(page);
  await openTopic(page, "nier");
  for (const item of items) await post(page, "/dev/item", { topic_id: 5, item });
  await expect(page.locator("#prompt .ptab").first()).toBeVisible();
  return page.locator("#prompt");
}

const review = (page: Page) => page.locator('#prompt [role="tab"]', { hasText: "Review" }).click();
const box = (page: Page) => page.getByLabel("Anything to add?");
const submit = (page: Page) => page.locator('#prompt [data-act="review-submit"]').click();

async function answerBoth(page: Page) {
  const prompt = await open(page, FORM);
  await prompt.locator(".opt", { hasText: "Postgres" }).click();
  await prompt.locator('[role="tab"]', { hasText: "Extras" }).click();
  await prompt.locator(".opt", { hasText: "Logs" }).click();
  await review(page);
  return prompt;
}

test.describe("UC-forms-12: free text on the Review step", () => {
  test("one box under the answers, sent with them", async ({ page }) => {
    const prompt = await answerBoth(page);
    await expect(box(page)).toHaveAttribute("placeholder", "Anything to add for the agent (optional)");
    await expect(box(page)).not.toBeFocused();
    const top = async (selector: string) => (await prompt.locator(selector).last().boundingBox())!.y;
    expect(await top(".rvr")).toBeLessThan(await top("textarea"));
    expect(await top("textarea")).toBeLessThan(await top(".rvacts"));
    await box(page).fill("keep the old table");
    await submit(page);
    await expect.poll(() => answersOf(page)).toMatchObject([{ note: "keep the old table", has_answers: true }]);
    await expect(page.locator("#thread .fl").last()).toContainText("Also: keep the old table");
  });

  test("the empty box is tall enough for its whole placeholder", async ({ page }) => {
    await answerBoth(page);
    const height = async () => (await box(page).boundingBox())!.height;
    const empty = await height();
    await box(page).fill((await box(page).getAttribute("placeholder"))!);
    expect(empty).toBeGreaterThanOrEqual(await height());
  });

  test("keys in the box type, Shift+Enter breaks the line, Tab leaves it, Enter submits", async ({ page, isMobile }) => {
    test.skip(!!isMobile, "keyboard flow");
    const prompt = await answerBoth(page);
    await box(page).click();
    await box(page).pressSequentially("1 2 ");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("End");
    await page.keyboard.press("Shift+Enter");
    await box(page).pressSequentially("two");
    await expect(box(page)).toHaveValue("1 2 \ntwo");
    expect(await answersOf(page)).toEqual([]);
    await page.keyboard.press("Tab");
    await expect(prompt).toBeFocused();
    await box(page).click();
    await page.keyboard.press("Enter");
    await expect.poll(() => answersOf(page)).toMatchObject([{ note: "1 2 \ntwo" }]);
  });

  test("the draft survives tabs and topics, and alone it is what gets sent", async ({ page }) => {
    const prompt = await open(page, FORM);
    await review(page);
    await box(page).fill("talk first");
    await prompt.locator('[role="tab"]', { hasText: "Database" }).click();
    await review(page);
    await expect(box(page)).toHaveValue("talk first");
    await page.locator('.slot[data-topic]:not([data-topic="nier"])').first().click();
    await openTopic(page, "nier");
    await review(page);
    await expect(box(page)).toHaveValue("talk first");
    await submit(page);
    await expect.poll(() => answersOf(page)).toMatchObject([{ note: "talk first", has_answers: true }]);
  });

  test("takes a file like the other fields", async ({ page }) => {
    await answerBoth(page);
    const put = page.waitForRequest((r) => r.method() === "PUT" && /\/folder\/in\/shot\.png/.test(r.url()));
    await page.locator("#prompt .pfrow input[type=file]").setInputFiles({ name: "shot.png", mimeType: "image/png", buffer: Buffer.from("png") });
    await put;
    await expect(box(page)).toHaveValue("@in/shot.png ");
  });

  test("Nier's own questions get it as an extra line, once", async ({ page }) => {
    const prompt = await open(page, own("Ship it?"), own("Tag it?"));
    await prompt.locator(".opt", { hasText: "Yes" }).first().click();
    await prompt.locator('[role="tab"]').nth(1).click();
    await prompt.locator(".opt", { hasText: "Yes" }).first().click();
    await review(page);
    await box(page).fill("after lunch");
    await submit(page);
    await expect.poll(async () => (await answersOf(page)).map((a) => a.also ?? null)).toEqual([null, "after lunch"]);
  });

  for (const theme of ["light", "dark"] as const) {
    test(`screenshot ${theme}`, async ({ page, isMobile }, info) => {
      await page.emulateMedia({ colorScheme: theme });
      if (isMobile) await page.setViewportSize({ width: 390, height: 844 });
      const prompt = await answerBoth(page);
      const shot = (name: string) => `test-results/review-note/${name}-${info.project.name}-${theme}.png`;
      await prompt.screenshot({ path: shot("review-empty") });
      await box(page).fill("Keep the old table for a week.\nAnd tell me before you drop it.");
      await prompt.screenshot({ path: shot("review-filled") });
      await submit(page);
      const line = page.locator("#thread .fl").last();
      await expect(line).toContainText("Also:");
      await line.screenshot({ path: shot("conversation") });
    });
  }
});
