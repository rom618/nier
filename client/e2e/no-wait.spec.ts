import { type Page, expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const DB = { question: "Which database?", header: "Database", options: [{ label: "SQLite" }, { label: "Postgres" }] };
const EXTRAS = { question: "Which extras?", header: "Extras", options: [{ label: "Auth" }, { label: "Logs" }] };
const SHIP = { question: "Ship it today?", header: "Ship", options: [{ label: "Yes" }, { label: "No" }] };
const ask = (text: string, ...questions: object[]) => ({ kind: "question", text, short: text, choices: [], allow_other: true, no_wait: true, questions });

const box = (page: Page) => page.locator("#msgbox");
const tabs = (page: Page) => page.locator("#prompt .ptab:not(.pdrop)", { hasText: /Database|Extras|Ship/ });

async function twoQuestionsArrive(page: Page) {
  await post(page, "/dev/item", { topic_id: 5, item: ask("Storage", DB, EXTRAS) });
  await post(page, "/dev/item", { topic_id: 5, item: ask("Release", SHIP) });
  await page.waitForTimeout(700);
  await expect(tabs(page)).toHaveCount(0);
}

/** Time then moves only through the test, so a slow machine cannot end a hold by itself. */
async function freezeClock(page: Page) {
  await page.clock.install();
  await page.clock.pauseAt(Date.now() + 60000);
}

async function typing(page: Page, text = "stop, use green") {
  await start(page);
  await openTopic(page, "nier");
  await freezeClock(page);
  await box(page).click();
  await page.keyboard.type(text);
  await twoQuestionsArrive(page);
}

const elsewhere = (page: Page) => page.locator('.slot[data-topic]:not([data-topic="nier"])').first();

/** Presses the last key, then expects nothing 9.5 s later and both forms 10.5 s later. */
async function showsTenSecondsAfter(page: Page, lastKey: () => Promise<unknown>, spent = 0) {
  await lastKey();
  await page.clock.runFor(9500 - spent);
  await page.waitForTimeout(700);
  await expect(tabs(page)).toHaveCount(0);
  await page.clock.runFor(1000);
  await expect(tabs(page)).toHaveCount(3);
}

async function openForms(page: Page) {
  const items = (await (await page.request.get("/api/items?blocking=true")).json()) as { topic_id: number; state: string; kind: string }[];
  return items.filter((i) => i.topic_id === 5 && i.state === "open" && i.kind === "question").length;
}

test.describe("UC-takeover-4: a held form shows 10 s after the last key", () => {
  test.describe.configure({ timeout: 90000 });

  test("stays hidden while pauses are under 10 s, then shows with the draft intact", async ({ page }) => {
    await typing(page);
    for (const key of ["!", " "]) {
      await page.clock.runFor(7000);
      await expect(tabs(page)).toHaveCount(0);
      await page.keyboard.type(key);
    }
    await showsTenSecondsAfter(page, () => page.keyboard.type("?"));
    await expect(box(page)).toHaveValue("stop, use green! ?");
  });

  test("after a paste", async ({ page, context }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    await typing(page);
    await page.evaluate(() => navigator.clipboard.writeText(" and blue"));
    await showsTenSecondsAfter(page, () => page.keyboard.press("Control+V"));
    await expect(box(page)).toHaveValue("stop, use green and blue");
  });

  test("with a very long draft", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await freezeClock(page);
    const long = "a long line of a very long draft\n".repeat(600);
    await box(page).fill(long);
    await twoQuestionsArrive(page);
    await showsTenSecondsAfter(page, () => page.keyboard.type("end"));
    await expect(box(page)).toHaveValue(`${long}end`);
  });

  test("when the person goes to another topic and back during the hold", async ({ page }) => {
    await typing(page);
    await showsTenSecondsAfter(
      page,
      async () => {
        await page.keyboard.type("!");
        await elsewhere(page).click();
        await page.clock.runFor(2000);
        await openTopic(page, "nier");
        await expect(tabs(page)).toHaveCount(0);
      },
      2000,
    );
    await expect(box(page)).toHaveValue("stop, use green!");
  });

  test("when the person comes back to the topic after the hold is over", async ({ page }) => {
    await typing(page);
    await elsewhere(page).click();
    await page.clock.runFor(11000);
    await openTopic(page, "nier");
    await expect(tabs(page)).toHaveCount(3);
    await expect(box(page)).toHaveValue("stop, use green");
  });

  test("UC-takeover-3: a message sent meanwhile closes neither, both are on screen and open", async ({ page }) => {
    await typing(page);
    await showsTenSecondsAfter(page, () => page.keyboard.press("Enter"));
    await expect(page.locator(".msg.user").last()).toContainText("stop, use green");
    expect(await openForms(page)).toBe(2);
    await expect(page.locator("#prompt .prn")).toHaveText("2 forms");
  });
});

test.describe("UC-forms-14: several forms", () => {
  async function halfFilled(page: Page) {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/item", { topic_id: 5, item: ask("Storage", DB, EXTRAS) });
    const prompt = page.locator("#prompt");
    await prompt.locator(".opt", { hasText: "Postgres" }).click();
    await prompt.locator('[role="tab"]', { hasText: "Extras" }).click();
    await expect(prompt.locator(".prq")).toHaveText("Which extras?");
    await prompt.getByLabel("Your answer").fill("metrics");
    await post(page, "/dev/item", { topic_id: 5, item: ask("Release", SHIP) });
    await expect(prompt.locator(".prn")).toHaveText("2 forms");
    return prompt;
  }

  test("a second form is added after and moves nothing, and Submit sends one complete form alone", async ({ page }) => {
    const prompt = await halfFilled(page);
    await expect(prompt.locator(".prq")).toHaveText("Which extras?");
    await expect(prompt.getByLabel("Your answer")).toHaveValue("metrics");
    await expect(tabs(page)).toHaveText([/Database/, /Extras/, /Ship/]);
    await prompt.locator('[role="tab"]', { hasText: "Review" }).click();
    await prompt.locator('[data-act="review-submit"]').click();
    await expect(tabs(page)).toHaveText([/Ship/]);
    expect(await openForms(page)).toBe(1);
  });

  for (const theme of ["light", "dark"] as const) {
    test(`screenshot ${theme}`, async ({ page, isMobile }, info) => {
      await page.emulateMedia({ colorScheme: theme });
      if (isMobile) await page.setViewportSize({ width: 390, height: 844 });
      const prompt = await halfFilled(page);
      await prompt.screenshot({ path: `test-results/no-wait/two-forms-${info.project.name}-${theme}.png` });
    });
  }
});

test("UC-takeover-4: a permission that arrives while the connection is cut waits like any other", async ({ page }) => {
  let answers = 0;
  page.on("request", (r) => {
    if (r.method() === "POST" && /\/api\/items\/\d+\/answer/.test(r.url())) answers++;
  });
  await start(page);
  await openTopic(page, "nier");
  await box(page).click();
  await page.keyboard.type("wait");
  await page.route("**/api/stream", (r) => r.abort());
  await post(page, "/dev/drop-stream", {});
  await post(page, "/dev/item", { topic_id: 5, item: {} });
  const listed = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/items");
  await page.unroute("**/api/stream");
  await listed;
  await page.waitForTimeout(500);
  await expect(page.locator("#prompt")).toHaveCount(0);
  await page.keyboard.press("1");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(500);
  expect(answers).toBe(0);
});
