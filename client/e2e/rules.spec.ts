import { type Page, expect, test } from "@playwright/test";
import { isPhone, start } from "./helpers";

const rows = (page: Page) => page.locator("#v-rules tbody tr[data-rule]");
const row = (page: Page, id: string) => page.locator(`#v-rules tr[data-rule="${id}"]`);
const ids = (page: Page) => rows(page).evaluateAll((list) => list.map((r) => r.getAttribute("data-rule")));
const saved = async (page: Page) => (await (await page.request.post("/dev/rules", { data: {} })).json()).saved as { id: string; body: { on: boolean } }[];

async function open(page: Page, me?: { phone?: boolean }) {
  await start(page, { me });
  await page.locator("#gear").click();
  await page.locator("#rulesBtn").click();
  await expect(row(page, "nier")).toBeVisible();
}

test.describe("rules", () => {
  test("UC-rules-1: one line per rule, the lowest order first, and a click on a line shows the text agents read", async ({ page }) => {
    await open(page);
    await expect(rows(page)).toHaveCount(16);
    expect((await ids(page)).slice(0, 3)).toEqual(["topic-1", "topic-2", "nier"]);
    await expect(page.locator("#v-rules .rsum").first()).toContainText("the lower number wins");
    await row(page, "questions").locator(".rname").click();
    await expect(page.locator("#v-rules .rtext .txt")).toHaveText("Before asking the user anything, look first.");
    await row(page, "questions").locator(".rname").click();
    await expect(page.locator("#v-rules .rtext")).toHaveCount(0);
  });

  test("UC-rules-2: what Nier needs has no box, and a box is saved at once", async ({ page }) => {
    test.skip(isPhone(page), "a phone only reads");
    await open(page);
    await expect(row(page, "tasks").getByRole("checkbox")).toHaveCount(0);
    await expect(row(page, "tasks").locator(".c-on")).toHaveText("always");
    const box = row(page, "questions").getByRole("checkbox");
    await box.click();
    await expect(box).toHaveAttribute("aria-checked", "false");
    await expect(row(page, "questions").locator(".c-state")).toHaveText("off");
    expect(await saved(page)).toEqual([{ id: "questions", body: { on: false } }]);
  });

  test("UC-rules-3: every column filters with several choices and sorts from its header", async ({ page }) => {
    test.skip(isPhone(page), "a phone only reads");
    await open(page);
    await expect(page.locator("#v-rules th .chevb")).toHaveCount(6);
    await page.getByRole("button", { name: "Filter From" }).click();
    for (const name of ["Topic recipe-box", "Topic trail-map", "Nier, needed"]) await page.getByRole("menuitemcheckbox", { name }).click();
    expect((await ids(page)).slice(0, 4)).toEqual(["questions", "quiet-list", "shared-builds", "plan-first"]);
    await page.getByRole("menuitemcheckbox", { name: "Nier, coding" }).click();
    expect(await ids(page)).toEqual(["questions", "quiet-list", "shared-builds"]);
    await page.keyboard.press("Escape");
    await page.locator("#v-rules th.c-size .thsort").click();
    expect(await ids(page)).toEqual(["shared-builds", "questions", "quiet-list"]);
    await page.locator("#v-rules th.c-size .thsort").click();
    expect(await ids(page)).toEqual(["quiet-list", "questions", "shared-builds"]);
  });

  test("UC-rules-4: on a phone width it reads: order and rule, its source under the name, no box", async ({ page }) => {
    test.skip(!isPhone(page), "phone width");
    await open(page);
    await expect(page.locator("#v-rules th")).toHaveText(["Order \u2191", "Rule"]);
    await expect(page.locator("#v-rules").getByRole("checkbox")).toHaveCount(0);
    await expect(row(page, "questions").locator(".rsub")).toHaveText("Nier, habit");
    await expect(page.locator("#v-rules .rsum").first()).toContainText("Change them at the computer.");
  });

  test("UC-rules-5: a paired phone reads and cannot change", async ({ page }) => {
    test.skip(isPhone(page), "the box is what a wide screen would offer");
    await open(page, { phone: true });
    const box = row(page, "questions").getByRole("checkbox");
    await expect(box).toHaveAttribute("aria-disabled", "true");
    await box.click({ force: true });
    await expect(box).toHaveAttribute("aria-checked", "true");
    expect(await saved(page)).toEqual([]);
  });

  test("UC-rules-6: the coding list keeps nothing before Use these rules, and Back changes nothing", async ({ page }) => {
    test.skip(isPhone(page), "a phone only reads");
    await open(page);
    await expect(page.locator("#codingCard")).toContainText("0 of 7 chosen");
    await page.locator("#codingChoose").click();
    const list = page.locator("#coding");
    const box = (id: string) => list.locator(`[data-rule="${id}"]`);
    await expect(list.locator('[aria-checked="true"]')).toHaveCount(4);
    await expect(list.locator(".txt")).toHaveText("Plan before code: what the agent reads.");
    await expect(box("model-roles")).toHaveAttribute("aria-disabled", "true");
    await expect(box("model-roles").locator(".tag")).toHaveText("choose the models first");
    await box("plan-first").click();
    await box("follow-plan").click();
    await expect(box("plan-first")).toHaveAttribute("aria-checked", "true");
    await page.locator("#codingBack").click();
    await expect(list).toHaveCount(0);
    expect(await saved(page)).toEqual([]);
    await page.locator("#codingChoose").click();
    await box("own-files").click();
    await page.locator("#codingUse").click();
    await expect(page.locator("#codingCard")).toContainText("3 of 7 chosen");
    expect((await saved(page)).map((s) => s.id)).toEqual(["plan-first", "review", "ui-proof"]);
    await row(page, "follow-plan").getByRole("checkbox").click();
    await expect(page.getByRole("status")).toHaveCount(0);
    await row(page, "plan-first").getByRole("checkbox").click();
    await expect(page.getByRole("status")).toHaveText("Also turned off: The coder follows the plan");
  });

  test("UC-rules-7: ticking Coding in the start-up form opens the list, and only confirming the form saves", async ({ page }) => {
    await start(page);
    await page.locator("#gear").click();
    await page.locator("#optionsBtn").click();
    const coding = page.locator('#options [data-option="coding"]');
    await coding.click();
    await page.locator("#codingUse").click();
    await expect(coding).toHaveAttribute("aria-checked", "true");
    await page.locator("#optLeave").click();
    expect(await saved(page)).toEqual([]);
    await page.locator("#optionsBtn").click();
    await expect(coding).toHaveAttribute("aria-checked", "false");
    await coding.click();
    await page.locator("#codingUse").click();
    await page.locator("#optApply").click();
    await expect(page.locator("#options")).toHaveCount(0);
    expect((await saved(page)).map((s) => s.id)).toEqual(["plan-first", "own-files", "review", "ui-proof"]);
  });

  test("UC-rules-8: with no repository the card takes an address; plugged in, its rules join the table; unplugged, they leave", async ({ page }) => {
    test.skip(isPhone(page), "a phone only reads");
    await open(page);
    const card = page.locator("#repoCard");
    await expect(card).toContainText("No rules repository yet");
    await expect(page.locator("#repoPlug")).toBeDisabled();
    await page.locator("#repoAddress").fill("/nowhere");
    await page.locator("#repoPlug").click();
    await expect(card.getByRole("alert")).toContainText("Nothing found at /nowhere");
    await expect(rows(page)).toHaveCount(16);
    await page.locator("#repoAddress").fill("/srv/garden-rules");
    await page.locator("#repoPlug").click();
    await expect(card).toContainText("garden-rules");
    await expect(card).toContainText(/Your repository, read today \d\d:\d\d, 1 rule changed/);
    await expect(rows(page)).toHaveCount(19);
    await expect(row(page, "repo-asking").locator(".c-state")).toHaveText("changed today");
    await expect(row(page, "questions").locator(".c-state")).toHaveText("garden-rules wins");
    await expect(row(page, "questions").getByRole("checkbox")).toHaveAttribute("aria-disabled", "true");
    await expect(row(page, "outside-0").getByRole("checkbox")).toHaveCount(0);
    await expect(row(page, "outside-0").locator(".c-order")).toHaveText("-");
    expect((await ids(page)).pop()).toBe("outside-0");
    await page.locator("#repoChange").click();
    await expect(page.locator("#repoAddress")).toHaveValue("/srv/garden-rules");
    await card.getByRole("button", { name: "Cancel" }).click();
    await page.locator("#repoUnplug").click();
    await expect(card).toContainText("No rules repository yet");
    await expect(rows(page)).toHaveCount(16);
  });

  test("UC-rules-11: the card and the table change by themselves when a read ends", async ({ page }) => {
    await start(page);
    await page.request.post("/dev/rules-read", { data: { read: false } });
    await page.locator("#gear").click();
    await page.locator("#rulesBtn").click();
    await expect(page.locator("#repoCard")).toContainText("Your repository, not read yet");
    await expect(row(page, "repo-tone")).toHaveCount(0);
    await page.request.post("/dev/rules-read", { data: { read: true } });
    await expect(page.locator("#repoCard")).toContainText("Your repository, read today");
    await expect(row(page, "repo-tone")).toBeVisible();
  });

  test("UC-rules-9: a phone reads the repository's part and has nothing to press", async ({ page }) => {
    test.skip(!isPhone(page), "phone width");
    await start(page);
    await page.request.post("/api/rules/repo", { data: { address: "/srv/garden-rules" } });
    await page.locator("#gear").click();
    await page.locator("#rulesBtn").click();
    await expect(page.locator("#repoCard")).toContainText("Your repository, read today");
    await expect(page.locator("#repoCard").getByRole("button")).toHaveCount(0);
    await expect(row(page, "questions").locator(".rsub").last()).toHaveText("garden-rules wins");
  });

  test("UC-rules-10: the company's rules have no box, and its card has nothing to press", async ({ page }) => {
    await start(page);
    await page.request.post("/api/rules/repo", { data: { address: "/srv/workshop-rules" } });
    await page.locator("#gear").click();
    await page.locator("#rulesBtn").click();
    const held = row(page, "repo-release");
    await expect(held.getByRole("checkbox")).toHaveCount(0);
    await expect(held).toContainText("from your company");
    await expect(page.locator("#repoCard")).toContainText("From your company, read today");
    await expect(page.locator("#repoCard").getByRole("button")).toHaveCount(0);
  });
});
