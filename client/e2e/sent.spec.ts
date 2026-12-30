import { type Page, expect, test } from "@playwright/test";
import { isPhone, openTopic, post, start } from "./helpers";

const CHAT_THREAD = 17;

const sent = (page: Page, topic: string, state: string, message: string, answer?: string) => post(page, "/dev/sent", { topic, state, message, answer });

async function openChat(page: Page) {
  await page.locator("#chatBtn").click();
  await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
}

async function seed(page: Page) {
  await sent(page, "camera", "working", "Import the two new albums");
  await sent(page, "music", "waiting", "Rescan the playlists");
  await sent(page, "editor", "answered", "Check the fallback fonts", "Fallback chain updated and pushed.");
}

const strip = (page: Page) => page.locator("#sentstrip");
const summary = (page: Page) => page.locator("#sentstrip .sum");
const rows = (page: Page) => page.locator("#sentstrip .sr");

async function unfold(page: Page) {
  await summary(page).click();
  await expect(summary(page)).toHaveAttribute("aria-expanded", "true");
}

test.describe("what Chat sent, above the conversation", () => {
  test("UC-chat-17: nothing sent, no line", async ({ page }) => {
    await start(page);
    await openChat(page);
    await expect(strip(page)).toHaveCount(0);
  });

  test("UC-chat-17: one closed line with the totals, opened by a click or the keyboard and remembered", async ({ page }) => {
    await start(page);
    await openChat(page);
    await seed(page);
    await expect(summary(page)).toHaveAttribute("aria-expanded", "false");
    await expect(summary(page).locator("[data-state]")).toHaveText(isPhone(page) ? ["1 waiting", "1 working", "1 answered"] : ["1 waiting for you", "1 working", "1 answered"]);
    await expect(summary(page).locator('[data-state="waiting"] .ind .dot')).toHaveCount(1);
    await expect(rows(page)).toHaveCount(0);
    await summary(page).focus();
    await page.keyboard.press("Enter");
    await expect(rows(page)).toHaveCount(3);
    await expect(rows(page).first()).toContainText("music");
    await page.keyboard.press("Space");
    await expect(rows(page)).toHaveCount(0);
    await unfold(page);
    await page.reload();
    await openChat(page);
    await expect(rows(page)).toHaveCount(3);
  });

  for (const way of ["button", "slot", "switcher"] as const) {
    test(`UC-chat-18: a topic visited by the ${way} leaves the line and the totals`, async ({ page }) => {
      await start(page);
      await openChat(page);
      await seed(page);
      await unfold(page);
      if (way === "button") await rows(page).filter({ hasText: "camera" }).locator('xpath=descendant-or-self::*[@data-act="open-topic"]').click();
      else if (way === "slot") await openTopic(page, "camera");
      else {
        await page.locator("#swBtn").dispatchEvent("click");
        await page.locator('.swopen[data-open="camera"]').click();
      }
      await expect(page.locator("#crumb .area").first()).toHaveText("camera");
      await openChat(page);
      await expect(rows(page)).toHaveCount(2);
      await expect(summary(page).locator('[data-state="working"]')).toHaveCount(0);
    });
  }

  test("UC-chat-18: it comes back when something new happens, and the line goes with the last one", async ({ page }) => {
    await start(page);
    await openChat(page);
    await sent(page, "camera", "working", "Import the two new albums");
    await unfold(page);
    await openTopic(page, "camera");
    await openChat(page);
    await expect(strip(page)).toHaveCount(0);
    await sent(page, "camera", "answered", "Import the two new albums", "Both albums are in.");
    await expect(summary(page).locator("[data-state]")).toHaveText(["1 answered"]);
    await expect(rows(page)).toHaveCount(1);
  });

  test("UC-chat-18: a visit in another window empties the line here too", async ({ page, context }) => {
    await start(page);
    await openChat(page);
    await sent(page, "camera", "waiting", "Import the two new albums");
    await expect(strip(page)).toHaveCount(1);
    const other = await context.newPage();
    await other.goto("/");
    await expect(other.locator(".slot[data-topic]").first()).toBeVisible();
    await openTopic(other, "camera");
    await expect(strip(page)).toHaveCount(0);
  });

  test("UC-open-topic-5: the button goes once its topic is visited and the sentence stays", async ({ page }) => {
    await start(page);
    await openChat(page);
    const topics = (await (await page.request.get("/api/topics")).json()) as { id: number; name: string }[];
    const camera = topics.find((t) => t.name === "camera")!;
    await post(page, "/dev/button", { thread_id: CHAT_THREAD, verb: "open-topic", text: "The albums are on camera.", open: { topic_id: camera.id, topic: camera.name } });
    const chip = page.locator("#inner .chip.opens");
    await expect(chip.locator('[data-act="open-topic"]')).toHaveText("Open camera");
    await openTopic(page, "camera");
    await openChat(page);
    await expect(chip).toContainText("The albums are on camera.");
    await expect(chip.locator('[data-act="open-topic"]')).toHaveCount(0);
  });

  test("UC-chat-19: a note card says no work is asked, and a click keeps the note", async ({ page }) => {
    await start(page);
    await openChat(page);
    await post(page, "/dev/route", { topic: "music", text: "We keep the playlists as they are.", note: true });
    const card = page.locator("#routecards .routecard.note");
    await expect(card.locator(".rctext")).toHaveText("NoteFor music");
    await expect(card.locator(".rcsim")).toHaveText("No work asked. music reads it with the next message it gets.");
    await expect(card.locator('[data-act="route-send"]')).toHaveText("Note it in music");
    await card.locator('[data-act="route-send"]').click();
    await expect(page.locator("#toastT")).toHaveText("Note kept for music");
    await expect(card).toHaveCount(0);
    await expect(page.locator("#inner")).toContainText("Note kept for music: it reads it with its next message.");
  });

  test("UC-chat-19: the note arrives in the topic as one folded line", async ({ page }) => {
    await start(page);
    await openTopic(page, "music");
    await post(page, "/dev/note", { thread_id: 10, text: "We keep the playlists as they are." });
    const note = page.locator("#inner details.appmsg").filter({ hasText: "Note from Chat, for your information" });
    await expect(note.locator("summary")).toHaveText("Note from Chat, for your information: We keep the playlists as they are.");
    await expect(note.locator(".appbody")).toBeHidden();
    await note.locator("summary").click();
    await expect(note.locator(".appbody")).toBeVisible();
  });
});
