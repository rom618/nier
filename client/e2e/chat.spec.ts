import { expect, test } from "@playwright/test";
import { post, sendMessage, start, isPhone } from "./helpers";

test.describe("chat", () => {
  test("UC-chat-3: Alt+C opens Chat, again returns, also from the box", async ({ page, isMobile }) => {
    test.skip(isMobile, "keys are for the desktop client");
    await start(page);
    await expect(page.locator("#crumb .area").first()).toHaveText("rabbit");
    await page.keyboard.press("Alt+c");
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator("#msgbox")).toBeFocused();
    await page.locator("#msgbox").press("Alt+c");
    await expect(page.locator("#crumb .area").first()).toHaveText("rabbit");
    await page.locator("#msgbox").focus();
    await page.locator("#msgbox").press("Alt+c");
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
  });

  test("UC-chat-3: the Chat button opens Chat and a message gets an answer", async ({ page }) => {
    await start(page);
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator("#chatBtn")).toHaveAttribute("aria-pressed", "true");
    await sendMessage(page, "what is 2 plus 2");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: what is 2 plus 2");
  });

  test("UC-chat-8: a reply that arrives while Chat is closed puts a blue dot on the Chat button, gone once read", async ({ page }) => {
    await start(page);
    const dot = page.locator("#chatBtn .dot.new");
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(dot).toHaveCount(0);
    await sendMessage(page, "what is 2 plus 2");
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("rabbit");
    await expect(dot).toBeVisible();
    await expect(page.locator("#chatBtn")).toHaveAttribute("aria-label", "Chat (Alt C): your turn");
    await page.locator("#chatBtn").click();
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: what is 2 plus 2");
    await expect(dot).toHaveCount(0);
  });

  test("UC-chat-3: Chat is not a slot and not in the switcher", async ({ page }) => {
    await start(page);
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator('.slot[data-topic="Chat"]')).toHaveCount(0);
    await page.locator("#swBtn").dispatchEvent("click");
    await expect(page.locator("#swres")).toBeVisible();
    await expect(page.locator('.swopen[data-open="Chat"]')).toHaveCount(0);
  });

  test("UC-chat-2: a route card sends nothing until the click, then Send to camera delivers it and Open follows", async ({ page }) => {
    await start(page);
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await post(page, "/dev/route", { topic: "camera", text: "import the new albums" });
    const card = page.locator("#routecards .routecard");
    await expect(card).toHaveCount(1);
    await expect(card.locator('[data-act="route-send"]')).toHaveText("Send to camera");
    await expect(card.locator('[data-act="route-dismiss"]')).toHaveText("Not now");
    const events = async () => ((await (await page.request.get("/api/threads/9/events")).json()) as { kind: string; body: { text?: string } }[]).filter((e) => e.kind === "user_text" && e.body.text === "import the new albums");
    expect(await events()).toHaveLength(0);
    await card.locator('[data-act="route-send"]').click();
    await expect(page.locator("#toastT")).toHaveText("Sent to camera");
    await expect(page.locator("#routecards")).toHaveCount(0);
    expect(await events()).toHaveLength(1);
    await page.locator("#toastGo").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
  });

  test("UC-chat-2: Not now sends nothing", async ({ page }) => {
    await start(page);
    await page.locator("#chatBtn").click();
    await post(page, "/dev/route", { topic: "camera", text: "import the new albums" });
    await page.locator('#routecards [data-act="route-dismiss"]').click();
    await expect(page.locator("#routecards")).toHaveCount(0);
    const list = (await (await page.request.get("/api/threads/9/events")).json()) as { body: { text?: string } }[];
    expect(list.filter((e) => e.body.text === "import the new albums")).toHaveLength(0);
  });

  test("UC-chat-14: Send all sends every card of the reply, and one that fails stays open and says why", async ({ page }) => {
    await start(page);
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await post(page, "/dev/route", { topic: "camera", text: "import the new albums" });
    const all = page.locator('#routecards [data-act="route-send-all"]');
    await expect(page.locator("#routecards .routecard")).toHaveCount(1);
    await expect(all).toHaveCount(0);
    await post(page, "/dev/route", { topic: "music", text: "rescan the playlists" });
    await post(page, "/dev/route", { topic: "editor", text: "check the fallback fonts", gone: true });
    await expect(page.locator("#routecards .routecard")).toHaveCount(3);
    await expect(all).toBeInViewport();
    await page.locator("#thread").evaluate((e) => e.scrollTo(0, 0));
    if (isPhone(page)) await expect(all).toBeInViewport();
    await page.locator("#thread").evaluate((e) => e.scrollTo(0, e.scrollHeight));
    const last = (await page.locator("#routecards .routecard").last().boundingBox())!;
    const button = (await all.boundingBox())!;
    expect(button.y > last.y).toBe(isPhone(page));
    const camera = page.locator("#routecards .routecard", { hasText: "camera" });
    await camera.locator('[data-act="route-edit"]').click();
    await camera.locator(".rcedit").fill("import the two new albums");
    await all.click();
    await expect(page.locator("#toastT")).toHaveText("Sent to camera, music");
    const left = page.locator("#routecards .routecard");
    await expect(left).toHaveCount(1);
    await expect(left.locator(".rcfail")).toHaveText("Not sent: topic is gone");
    await expect(all).toHaveCount(0);
    const texts = async (thread: number) => ((await (await page.request.get(`/api/threads/${thread}/events`)).json()) as { body: { text?: string } }[]).map((e) => e.body.text);
    expect(await texts(9)).toContain("import the two new albums");
    expect(await texts(10)).toContain("rescan the playlists");
    expect(await texts(11)).not.toContain("check the fallback fonts");
  });
});
