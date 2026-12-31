import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { isPhone, openTopic, post, sideView, start } from "./helpers";
import { NOW, at, drawn, held, listener } from "./listeners-data";

/** `FRENCH_PICS=<folder>`: each screen is also saved there, in both languages and both themes. */
const PICS = process.env.FRENCH_PICS;

const DAY = 86_400_000;
const phones = () => [
  { id: 1, name: "Kitchen phone", created: Date.now() - 17 * DAY, last_seen: Date.now() - 5 * 60_000 },
  { id: 3, name: "Travel phone", created: Date.now() - 9 * DAY, last_seen: Date.now() - 4 * DAY, refused_at: Date.now() - 2 * DAY, refused_from: "desk-2" },
];

const gear = async (page: Page, button?: string) => {
  await page.locator("#gear").click();
  if (button) await page.locator(button).click();
};

const pool = async (page: Page) => {
  await post(page, "/dev/usage", { model: "pool" });
  await page.reload();
  await expect(page.locator(".slot[data-topic]").first()).toBeVisible();
};

const thread = async (page: Page, action: string) => {
  await page.locator("#more").click();
  await page.locator(action).click();
};

const sort = async (page: Page) => {
  await gear(page, "#helpBtn");
  await page.locator("#helpSort").click();
};

const listeners = async (page: Page, data: Record<string, unknown>) => {
  await page.clock.setFixedTime(NOW);
  await post(page, "/dev/listeners", data);
  if (isPhone(page) && (await page.locator("#listenersChip").isHidden())) await thread(page, "#listenersMenu");
  else await page.locator("#listenersChip").click();
  await expect(page.locator("#listeners")).toBeVisible();
};

const parcel = () => listener(1, "Parcel tracking", { last_call: at(13, 20), last_call_note: "Refused: no proof. Headers received: X-Acme-Signature, X-Acme-Time" });

const listenerPage = async (page: Page, name: string, data: Record<string, unknown>) => {
  await listeners(page, data);
  await page.locator(`#listeners tr[data-listener="${name}"] .nm`).click();
};

type Screen = { name: string; go: (page: Page) => Promise<unknown>; only?: "desktop" | "iphone" };

const SCREENS: Screen[] = [
  { name: "chat", go: async () => {} },
  { name: "permission", go: (page) => page.locator("#prompt .ptab").nth(1).click() },
  { name: "composer-commands", go: async (page) => {
    await openTopic(page, "camera");
    await page.locator("#msgbox").fill("/");
  } },
  { name: "settings", go: (page) => gear(page) },
  { name: "settings-phones", go: async (page) => {
    await post(page, "/dev/phones", { list: phones() });
    await gear(page);
    await page.locator("#phones").scrollIntoViewIfNeeded();
  } },
  { name: "add-phone", go: async (page) => {
    await post(page, "/dev/phones", {});
    await gear(page);
    await page.locator("#addPhoneBtn").click();
  } },
  { name: "help", go: (page) => gear(page, "#helpBtn") },
  { name: "options", go: (page) => gear(page, "#optionsBtn") },
  { name: "rules", go: (page) => gear(page, "#rulesBtn") },
  { name: "rules-repository", only: "desktop", go: async (page) => {
    await gear(page, "#rulesBtn");
    await page.locator("#repoAddress").fill("/srv/garden-rules");
    await page.locator("#repoPlug").click();
    await expect(page.locator('tr[data-rule="repo-asking"]')).toBeVisible();
    await page.locator("#repoCard").scrollIntoViewIfNeeded();
  } },
  { name: "stats", go: (page) => page.locator("#statsBtn").click() },
  { name: "stats-pool", go: async (page) => {
    await pool(page);
    await page.locator("#statsBtn").click();
    await expect(page.locator("#poolCard")).toBeVisible();
  } },
  { name: "usage", go: async (page) => {
    await pool(page);
    await (isPhone(page) ? page.locator("#ustrip").click() : page.locator("#upool").hover());
    await expect(page.locator("#utip .ur").first()).toBeVisible();
  } },
  { name: "switcher", go: (page) => page.locator("#swBtn").dispatchEvent("click") },
  { name: "road-map", go: async (page) => {
    await page.locator("#roadmapBtn").click();
    await expect(page.locator("#v-roadmap .rn").first()).toBeVisible();
  } },
  { name: "sort", go: sort },
  { name: "sort-preview", go: async (page) => {
    await sort(page);
    await page.locator("#acceptAllRun").click();
    await expect(page.locator("#acceptPreview")).toBeVisible();
  } },
  { name: "applied", go: async (page) => {
    await sort(page);
    await page.locator("#acceptAllRun").click();
    await page.locator("#tabApplied").click();
  } },
  { name: "files", go: async (page) => {
    await sideView(page, "files");
    await expect(page.locator('#filesPanel [data-path="out/report.html"]')).toBeVisible();
  } },
  { name: "files-preview", go: async (page) => {
    await sideView(page, "files");
    await page.locator('#filesPanel [data-path="out/notes.md"] .frn').click();
    await expect(page.locator("#filePreview h2")).toBeVisible();
  } },
  { name: "history", go: async (page) => {
    await page.locator("#history summary").click();
    await page.locator('.hs[data-transcript="101"] .hrow').click();
    await expect(page.locator('.hs[data-transcript="101"] .hbody .msg').first()).toBeVisible();
    await page.locator("#history").scrollIntoViewIfNeeded();
  } },
  { name: "reader", go: async (page) => {
    await page.locator("#brand").click();
    await expect(page.locator("#v-reader")).toBeVisible();
  } },
  { name: "topic-info", go: async (page) => {
    await openTopic(page, "nier");
    await thread(page, "#topicInfo");
    await expect(page.locator("#infoGoal")).toHaveValue(/desktop client/);
  } },
  { name: "move", go: async (page) => {
    await thread(page, "#moveThread");
    await page.locator('.swopen[data-open="camera"]').click();
    await expect(page.locator("#mvc")).toBeVisible();
  } },
  { name: "app-messages", go: async (page) => {
    await openTopic(page, "music");
    await page.locator(".msg.fromapp summary").first().click({ position: { x: 6, y: 6 } });
  } },
  { name: "sub-agents", go: async (page) => {
    await openTopic(page, "nier");
    await post(page, "/dev/runs", {});
    await sideView(page, "agents");
    await expect(page.locator("#agbody .agr").first()).toBeVisible();
    await page.locator("#agbody .agdone summary").click();
  } },
  { name: "sub-agent", go: async (page) => {
    await openTopic(page, "nier");
    await post(page, "/dev/runs", {});
    await sideView(page, "agents");
    await page.locator("#agbody .agr").first().click();
    await expect(page.locator("#agview .agfacts")).toBeVisible();
  } },
  { name: "update-cards", go: async (page) => {
    await post(page, "/dev/updates", { cards: [{}, { id: "topic-goals", title: "Write the missing goals" }] });
    await expect(page.locator('.slot[data-topic="nier-update"]')).toBeAttached();
    await openTopic(page, "nier-update");
    await expect(page.locator("#updatecards .upcard").first()).toBeVisible();
  } },
  { name: "listeners", go: async (page) => {
    await listeners(page, { list: drawn(), hook: { url: "https://hooks.example.com", port: 7343, app_port: 7340, status: "open" } });
    await expect(page.locator('#listeners tr[data-listener="Old catalogue"]')).toBeVisible();
  } },
  { name: "listeners-add", go: async (page) => {
    await listeners(page, { list: [] });
    await page.locator("#listeners .lempty .opt").first().click();
  } },
  { name: "listeners-history", go: async (page) => {
    await listenerPage(page, "Review comments", { list: drawn(), signals: { 2: held } });
    await expect(page.locator("#listeners .warnbox.hold")).toBeVisible();
  } },
  { name: "listeners-connect", go: async (page) => {
    await listenerPage(page, "Parcel tracking", { list: [parcel()] });
    await page.locator("#listeners .lsh button.sm").first().click();
    await expect(page.locator("#listeners .rds")).toBeVisible();
  } },
  { name: "listeners-by-hand", go: async (page) => {
    await listenerPage(page, "Parcel tracking", { list: [parcel()] });
    await page.locator("#listeners .lsh button.sm").first().click();
    await page.locator("#listeners .hand").click();
    await expect(page.locator("#listeners .warnbox")).toBeVisible();
  } },
  { name: "listeners-outside", go: async (page) => {
    await listeners(page, { list: drawn() });
    await page.locator("#listeners .lsf button").click();
    await expect(page.locator("#listeners .lcall")).toBeVisible();
  } },
  { name: "listener-question", go: async (page) => {
    const rule = { name: "Payment page", source: "command", target: "curl -fsS https://status.example.com/api/payments", every_min: 5, effect: "prompt", effect_text: "Say what changed.", with_text: true };
    const body = JSON.stringify({ verb: "propose-listener", data: { id: 3, before: { ...rule, every_min: 15 }, now: rule } });
    const said = { text: { text: "Change listener: Payment page", key: "Change listener: {name}", args: { name: "Payment page" } } };
    const item = { kind: "proposal", said, text: "Change listener: Payment page", short: "Change listener: Payment page", body, blocking: true, choices: [{ id: "accept", label: "Accept" }, { id: "refuse", label: "Refuse" }] };
    await post(page, "/dev/item", { topic_id: 5, item });
    await openTopic(page, "nier");
    await expect(page.locator("#prompt [data-listener-card]")).toBeVisible();
  } },
  { name: "disk", go: async (page) => {
    await post(page, "/dev/disk", { low: true, free_bytes: 3 * 1024 ** 3 });
    await expect(page.locator("#diskBanner")).toBeVisible();
  } },
  { name: "connection-lost", go: async (page) => {
    await page.route("**/api/**", (r) => r.abort());
    await page.reload();
    await expect(page.locator("#offline")).toBeVisible();
  } },
];

/** What a person or an agent wrote, whose length decides, not the language; and rows made to take two lines. */
const DATA = ".swlast, #crumb *";
const WRAPS = `${DATA}, .aci, .opt`;

/** What is clipped or sticks out of its box, and the height of each control, by place in the page. */
function layout({ data, wraps }: { data: string; wraps: string }) {
  const place = (el: Element): string => (el === document.body || !el.parentElement ? "body" : `${place(el.parentElement)}>${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ""}:${[...el.parentElement.children].indexOf(el)}`);
  const cut: Record<string, string> = {};
  for (const el of document.querySelectorAll<HTMLElement>(".opt *, .setrow button, .phead button")) {
    const box = el.parentElement!.getBoundingClientRect();
    if (el.getClientRects().length && el.getBoundingClientRect().right > box.right + 1) cut[`out ${el.className} ${[...document.querySelectorAll("body *")].indexOf(el)}`] = el.outerHTML.slice(0, 80);
  }
  const tall: Record<string, { height: number; text: string }> = {};
  for (const el of document.querySelectorAll<HTMLElement>("body *")) {
    if (!el.getClientRects().length || !el.innerText?.trim() || el.matches(data)) continue;
    const style = getComputedStyle(el);
    const hides = style.overflowX === "hidden" || style.overflowX === "clip" || style.textOverflow === "ellipsis";
    const clamped = style.getPropertyValue("-webkit-line-clamp") !== "none" && el.scrollHeight > el.clientHeight + 1;
    if ((hides && el.scrollWidth > el.clientWidth + 1) || clamped) cut[place(el)] = el.innerText.slice(0, 80);
    if (!el.matches(wraps) && el.matches("button, [role=tab], [role=radio], summary, th, .tag")) tall[place(el)] = { height: el.getBoundingClientRect().height, text: el.innerText.slice(0, 80) };
  }
  return { cut, tall, wide: document.documentElement.scrollWidth - document.documentElement.clientWidth };
}

test.describe("French screens", () => {
  test.skip(!!process.env.NIER_WALK, "the walk replaces the French file");

  for (const screen of SCREENS) {
    test(`UC-language-3: ${screen.name} cuts nothing English does not cut`, async ({ browser }, info) => {
      test.skip(screen.only !== undefined && screen.only !== info.project.name, `${screen.only} only`);
      const seen = [];
      for (const lang of ["en", "fr"]) {
        const context = await browser.newContext({ ...info.project.use, locale: lang === "fr" ? "fr-FR" : "en-US" });
        const page = await context.newPage();
        await start(page);
        await screen.go(page);
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await page.waitForTimeout(500);
        seen.push(await page.evaluate(layout, { data: DATA, wraps: WRAPS }));
        if (PICS) {
          for (const theme of ["light", "dark"] as const) {
            await page.emulateMedia({ colorScheme: theme });
            await page.waitForTimeout(200);
            await page.screenshot({ path: join(PICS, `${screen.name}-${isPhone(page) ? "phone" : "desktop"}-${theme}-${lang}.png`) });
          }
        }
        await context.close();
      }
      const [en, fr] = seen;
      expect.soft(Object.entries(fr.cut).filter(([at]) => !(at in en.cut)), "cut in French only").toEqual([]);
      expect.soft(Object.entries(fr.tall).filter(([at, box]) => at in en.tall && box.height > en.tall[at].height + 8).map(([at, box]) => [at, box.text, en.tall[at].text]), "taller in French").toEqual([]);
      expect(fr.wide, "page wider than the window").toBeLessThanOrEqual(en.wide);
    });
  }
});
