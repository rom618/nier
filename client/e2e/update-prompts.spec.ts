import { type Page, expect, test } from "@playwright/test";
import { FAKE_ROWS, fakeRun } from "../dev/fake-updates";
import { isPhone, openTopic, post, start } from "./helpers";

async function open(page: Page, cards: object[], talk = false) {
  await start(page);
  await post(page, "/dev/updates", { cards, talk });
  if (isPhone(page)) {
    await expect(page.locator('.slot[data-topic="nier-update"]')).toBeAttached();
  }
  await openTopic(page, "nier-update");
}

const card = (page: Page) => page.locator("#updatecards .upcard").first();

test.describe("update cards", () => {
  test("UC-update-1: an offered card says what it will do and shows the rows and the prompt", async ({ page }) => {
    await open(page, [{}]);
    await expect(card(page).locator(".uphead")).toContainText("Sort the old Later tasks");
    await expect(card(page).locator(".fst")).toHaveText("offered");
    await expect(card(page).locator(".upfacts")).toContainText("14 open tasks");
    await expect(card(page).locator(".upfacts")).toContainText("tasks, and only these 14; closes a task only with proof or your answer");
    await expect(card(page).locator(".upfacts")).toContainText("opus \u00b7 high effort");
    await expect(card(page)).not.toContainText("computer only");
    await expect(page.getByText("One answer")).toHaveCount(0);
    await expect(page.locator("#msgbox")).toBeVisible();
    await card(page).getByRole("button", { name: "Show them" }).click();
    await expect(card(page).locator(".uplist li")).toHaveText(FAKE_ROWS);
    await card(page).getByText("Read the full prompt").click();
    await expect(card(page).locator("pre")).toContainText("Many open tasks");
  });

  for (const talk of [false, true]) {
    test(`UC-update-1: the first opening shows the first offered card from its title${talk ? ", later ones the end as before" : ""}`, async ({ page }) => {
      await open(page, [{}, { id: "topic-goals", title: "Write the missing goals" }], talk);
      const title = card(page).locator(".uphead");
      await expect(page.locator("#updatecards .upcard")).toHaveCount(2);
      await expect(title).toBeInViewport({ ratio: 1 });
      if (!talk) return;
      await page.locator("#thread").evaluate((el) => el.scrollTo(0, el.scrollHeight));
      await expect(title).not.toBeInViewport({ ratio: 1 });
      await openTopic(page, "rabbit");
      await openTopic(page, "nier-update");
      await expect(page.locator("#updatecards .upcard")).toHaveCount(2);
      await expect(title).not.toBeInViewport({ ratio: 1 });
    });
  }

  test("UC-update-2: Accept sends the words; Skip folds the card", async ({ page }) => {
    await open(page, [{}]);
    await card(page).getByLabel("Anything to add?").fill("keep garden tasks");
    const sent = page.waitForRequest((r) => r.url().endsWith("/api/update-prompts/later-sort/answer"));
    await card(page).getByRole("button", { name: "Accept" }).click();
    expect((await sent).postDataJSON()).toEqual({ choice: "accept", words: "keep garden tasks" });
    await expect(card(page).locator(".upline")).toHaveText("10 of 14 tasks settled.");
    await expect(card(page).locator(".fst")).toContainText("working");
    await card(page).getByRole("button", { name: "Stop" }).click();
    await expect(card(page).locator(".upfail")).toHaveText("stopped by you");
    await card(page).getByRole("button", { name: "Leave it" }).click();
    await expect(page.locator("#updatecards .uprow")).toContainText("Sort the old Later tasks \u00b7 skipped");
    await page.locator("#updatecards .uprow").getByRole("button", { name: "Read" }).click();
    await expect(page.locator("#updatecards .upfacts")).toBeVisible();
  });

  test("UC-update-3: the running card sits under the agent's work, whose prompt is folded", async ({ page }) => {
    await open(page, [{ state: "running", run: fakeRun({ left: FAKE_ROWS.map((label, id) => ({ subject: "item", id, label, topic_id: 1 })) }) }], true);
    await expect(page.locator(".msg.fromapp summary")).toContainText("Nier sent the prompt of this update");
    await expect(card(page).locator(".fst")).toHaveText("working \u00b7 12 min");
  });

  test("UC-update-5: Undo shows what goes back, then names what stays", async ({ page }) => {
    const kept = [{ subject: "item" as const, id: 1, label: "Renew the garden club card", reason: "only you can pay it" }];
    const changes = [{ action: "item_close", count: 7 }, { action: "item_owner", count: 4 }];
    await open(page, [{ state: "done", run: fakeRun({ result: "done", changes, standing: 11, kept }) }]);
    await expect(card(page).locator(".upline")).toHaveText("Checked by Nier: nothing is left to do. 7 tasks closed, 4 given to an agent, 1 left as it is:");
    await card(page).getByRole("button", { name: "Show the 11 changes" }).click();
    await expect(card(page)).toContainText("Buy the new hose");
    await card(page).getByRole("button", { name: "Undo", exact: true }).click();
    await expect(card(page).locator(".uplan")).toContainText("10 changes go back: 6 tasks open again, 4 tasks return to you.");
    await expect(card(page).locator(".uplan")).toContainText("1 stays: \u201cClean the water tank\u201d. You changed it since.");
    await expect(card(page)).not.toContainText("undo refused");
    await card(page).getByRole("button", { name: "Confirm undo" }).click();
    await expect(card(page).locator(".fst")).toHaveText("undone");
    await expect(card(page).locator(".upline")).toHaveText("10 of 11 changes undone. 1 stays as it is:");
    await expect(card(page).locator(".uplist li")).toHaveText("Clean the water tank \u00b7 you changed it since");
    await expect(card(page).getByRole("button", { name: "Undo the rest" })).toBeVisible();
  });

  test("UC-update-1: the rail row of a card opens its conversation", async ({ page }) => {
    await start(page);
    await post(page, "/dev/updates", { cards: [{}] });
    await page.locator(isPhone(page) ? "#needChip" : "#todoBtn").click();
    const row = page.locator("#rb .ri", { hasText: "Sort the old Later tasks" });
    await expect(row.getByRole("button", { name: "Open" })).toBeVisible();
    await row.getByRole("button", { name: "Open" }).click();
    await expect(page.locator("#crumb")).toContainText("Update 0.2.1");
    await expect(card(page)).toBeVisible();
  });
});
