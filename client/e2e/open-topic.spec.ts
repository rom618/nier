import { type Page, expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const SHOTS = "test-results/shots";
const LONG = "quarterly-renewal-of-every-shared-service-account-and-its-access-keys";

async function target(page: Page) {
  const topics = (await (await page.request.get("/api/topics")).json()) as { id: number; name: string; threads: { id: number; title: string }[] }[];
  const topic = topics.find((t) => t.name === "cine")!;
  const thread = topic.threads[0];
  await post(page, "/dev/assistant", { thread_id: thread.id, text: "The service accounts are listed in the vault." });
  for (let i = 1; i <= 30; i++) await post(page, "/dev/assistant", { thread_id: thread.id, text: `Later note ${i}` });
  const events = (await (await page.request.get(`/api/threads/${thread.id}/events`)).json()) as { id: number; body: { text?: string } }[];
  const event = events.find((e) => e.body.text?.startsWith("The service accounts"))!;
  return { topic_id: topic.id, topic: topic.name, thread_id: thread.id, thread: thread.title, event_id: event.id };
}

const press = (page: Page, open: object, text = "It is in another conversation.") => post(page, "/dev/button", { thread_id: 1, verb: "open-topic", text, open });

test.describe("a button that opens a topic", () => {
  test("UC-open-topic-1: the line shows a button; a click opens the topic on the message", async ({ page }) => {
    await start(page);
    await press(page, await target(page));
    const button = page.locator('#inner [data-act="open-topic"]');
    await expect(button).toHaveText(/^Open cine/);
    await expect(button.locator("xpath=..")).toContainText("It is in another conversation.");
    await button.click();
    await expect(page.locator("#crumb .area").first()).toHaveText("cine");
    const jumped = page.locator("#inner > .msg.jumped");
    await expect(jumped).toContainText("The service accounts are listed in the vault.");
    await expect(jumped).toBeInViewport();
  });

  test("UC-open-topic-2: the button is still there after a reload and works from the keyboard", async ({ page }) => {
    await start(page);
    const topics = (await (await page.request.get("/api/topics")).json()) as { id: number; name: string; threads: { id: number }[] }[];
    const rabbit = topics.find((t) => t.name === "rabbit")!;
    await post(page, "/dev/button", { thread_id: topics.find((t) => t.name === "tundra")!.threads[0].id, verb: "open-topic", text: "That was on rabbit.", open: { topic_id: rabbit.id, topic: rabbit.name } });
    await openTopic(page, "tundra");
    await page.reload();
    const button = page.locator('#inner [data-act="open-topic"]');
    await expect(button).toHaveText("Open rabbit");
    await button.focus();
    await page.keyboard.press("Enter");
    await expect(page.locator("#crumb .area").first()).toHaveText("rabbit");
  });

  test("UC-open-topic-3: a topic that is gone is said, not ignored", async ({ page }) => {
    await start(page);
    await press(page, { topic_id: 999, topic: "old-stuff", thread_id: 999 });
    await page.locator('#inner [data-act="open-topic"]').click();
    await expect(page.getByText("old-stuff can no longer be opened")).toBeVisible();
    await expect(page.locator("#crumb")).toContainText("rabbit");
  });

  for (const theme of ["light", "dark"] as const) {
    test(`UC-open-topic-4: a long name stays inside the screen, ${theme}`, async ({ page, isMobile }) => {
      await page.emulateMedia({ colorScheme: theme });
      if (isMobile) await page.setViewportSize({ width: 390, height: 844 });
      await start(page);
      const open = await target(page);
      await press(page, { topic_id: open.topic_id, topic: open.topic });
      await press(page, { ...open, topic: LONG, thread: "rotation of the keys before the deadline" }, "The rotation is being discussed over there.");
      const button = page.locator('#inner [data-act="open-topic"]').last();
      await expect(button).toBeInViewport();
      const box = (await button.boundingBox())!;
      expect(box.x + box.width).toBeLessThanOrEqual(page.viewportSize()!.width);
      if (isMobile) expect(box.height).toBeGreaterThanOrEqual(44);
      await page.screenshot({ path: `${SHOTS}/open-topic-${isMobile ? "390" : "desktop"}-${theme}.png` });
    });
  }
});
