import { expect, test } from "@playwright/test";
import { isPhone, openTopic, post, sideView, start } from "./helpers";

for (const colorScheme of ["light", "dark"] as const) {
  test(`a sub-agent Nier started appears, opens, updates and stops, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/runs", {});
    await sideView(page, "agents");
    const list = page.locator("#agbody");
    const codex = list.locator(".agr", { hasText: "Review the payment form" });
    await expect(codex).toContainText("Codex \u00b7 gpt-6-astra \u00b7 active 2m");
    await expect(list.locator(".agr", { hasText: "Write the migration notes" })).toContainText("queued \u00b7 Claude Code \u00b7 opus");
    await expect(list.locator(".agr", { hasText: "Write the migration notes" })).toContainText("waiting for memory: needs 0.5 GB, 0.3 GB free");
    await expect(list.getByRole("button", { name: /^Stop / })).toHaveCount(2);
    await expect(list.getByRole("button", { name: "Stop Explore the test folder" })).toHaveCount(0);
    await list.locator(".agdone summary").click();
    await expect(list.locator(".agr", { hasText: "Check the French wording" })).toContainText("usage limit");
    await expect(list.locator(".agr", { hasText: "List the unused styles" })).toContainText("haiku, answered by gpt-other");
    await expect(list.locator(".agr", { hasText: "Try the upload twice" })).not.toContainText("answered by");

    await codex.click();
    const view = page.locator("#agview");
    await expect(view.locator(".agfacts")).toContainText("Read: changes no file \u00b7 no network");
    await expect(view.locator(".agfacts")).toContainText("\u201cyes, ask Codex to review it\u201d");
    await expect(view.locator(".trl")).toHaveCount(1);
    await post(page, "/dev/run-step", { arg: "npm test -- payment" });
    await expect(view.locator(".trl")).toHaveCount(2);
    const wide = await view.evaluate((el) => el.scrollWidth > el.clientWidth);
    expect(wide, "nothing sticks out of the page").toBe(false);
    await view.getByRole("button", { name: "Stop", exact: true }).click();
    await expect(view.locator(".agwhy")).toContainText("Stopped.");
    await expect(view.getByRole("button", { name: "Stop", exact: true })).toHaveCount(0);
    if (isPhone(page)) {
      await page.locator("#agBack").click();
      await sideView(page, "agents");
    }
    await list.getByRole("button", { name: "Stop Write the migration notes" }).click();
    await expect(list.getByRole("button", { name: /^Stop / })).toHaveCount(0);
    await list.locator(".agr", { hasText: "Write the migration notes" }).click();
    await expect(view.locator(".agwhy")).toHaveText("Stopped before it started.");
  });
}

test("the access of a Codex run is what Codex reported, and nothing it did not", async ({ page }) => {
  await start(page);
  await openTopic(page, "nier");
  await post(page, "/dev/runs", {});
  await sideView(page, "agents");
  const open = async (title: string) => {
    const row = page.locator("#agbody .agr", { hasText: title });
    if (!(await row.isVisible())) await page.locator("#agbody .agdone summary").click();
    await row.click();
    await expect(page.locator("#crumb h1")).toHaveText(title);
  };
  const access = page.locator("#agview .agfacts dt:has-text('Access') + dd");
  await open("Count the test files");
  await expect(access).toHaveText("Codex\u2019s managed profile \"example-profile\" \u00b7 network on");
  if (isPhone(page)) {
    await page.locator("#agBack").click();
    await sideView(page, "agents");
  }
  await open("Check the French wording");
  await expect(access).toHaveText("Read: changes no file");
});

test("a phone paired with limited rights gets no Stop", async ({ page }) => {
  await start(page, { me: { phone: true } });
  await openTopic(page, "nier");
  await post(page, "/dev/runs", {});
  await sideView(page, "agents");
  await expect(page.locator("#agbody .agr", { hasText: "Review the payment form" })).toBeVisible();
  await expect(page.getByRole("button", { name: /^Stop / })).toHaveCount(0);
  await page.locator("#agbody .agr", { hasText: "Review the payment form" }).click();
  await expect(page.locator("#agview .agfacts")).toBeVisible();
  await expect(page.getByRole("button", { name: "Stop", exact: true })).toHaveCount(0);
});

test("the header leaves one line to the title of an opened sub-agent", async ({ page }) => {
  await start(page);
  await openTopic(page, "nier");
  await post(page, "/dev/runs", {});
  await sideView(page, "agents");
  await page.locator("#agbody .agr", { hasText: "Review the payment form" }).click();
  const title = page.locator("#crumb h1");
  await expect(title).toHaveText("Review the payment form");
  expect((await title.boundingBox())!.height).toBeLessThan(30);
  await expect(page.locator(".chead #done")).toBeVisible();
  expect(await page.locator(".chead").evaluate((el) => el.scrollWidth > el.clientWidth), "nothing sticks out of the header").toBe(false);
});
