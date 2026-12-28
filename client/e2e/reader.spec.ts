import { expect, test } from "@playwright/test";
import { type Page, expect as ex } from "@playwright/test";
import { isPhone, openTopic, sideView, start } from "./helpers";

const unfold = async (page: Page) => {
  await ex(page.locator(".rfold").first()).toBeVisible();
  const closed = page.locator('.rfold[aria-expanded="false"]');
  while ((await closed.count()) > 0) await closed.first().click();
};

const toList = async (page: Page) => {
  if (await page.locator("#readerList").isVisible()) await page.locator("#readerList").click();
};

test.describe("reader", () => {
  test("UC-reader-1: the logo opens the packages by category with tags, a package opens its overview, Back returns", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await expect(page.locator("#v-reader")).toBeVisible();
    await expect(page.locator(".rsec")).toHaveCount(2);
    await expect(page.locator(".rsec").first()).toHaveAttribute("data-section", "agents");
    await expect(page.locator('.rsec[data-section="development"] .rfold')).toContainText("Development");
    await expect(page.locator('[data-section="agents"] .rrow')).toHaveCount(0);
    await expect(page.locator("#readerLog")).toHaveCount(0);
    await unfold(page);
    const row = page.locator('.rrow[data-path="servers/package.yaml"]');
    await expect(row.locator(".rs")).toHaveText("The reference pages of the servers: hosts, network and backups.");
    await expect(row.locator(".rtags .rstat")).toHaveText(["tech, ops", "All tools"]);
    await row.click();
    await expect(page.locator("#readerPath")).toHaveText("catalog/servers/package.yaml");
    await expect(page.locator("#readerFront .rtitle")).toHaveText("Server administration");
    await expect(page.locator("#readerFront .rsum")).toContainText("The reference pages of the servers");
    await expect(page.locator("#readerDoc")).toContainText("Who it is for: tech, ops");
    await expect(page.locator('[data-section="development"] .rrow.kid')).toHaveText(["What it does", "Skill: ssh"]);
    await page.locator("#readerBack").click();
    await expect(page.locator("#v-reader")).toHaveCount(0);
    await expect(page.locator("#crumb")).toContainText("rabbit");
  });

  test("UC-reader-2: relative links open in place and links leaving the repo do not", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await unfold(page);
    await page.locator('.rrow[data-path="servers/package.yaml"]').click();
    await page.locator('#readerDoc a.mdpage:has-text("What it does")').click();
    await expect(page.locator("#readerPath")).toHaveText("catalog/servers/README.md");
    await expect(page.locator('#readerDoc a:has-text("link outside the folder")')).toHaveCount(0);
    await page.locator('#readerDoc a.mdpage:has-text("ssh")').click();
    await expect(page.locator("#readerPath")).toHaveText("catalog/servers/skills/ssh/SKILL.md");
    await page.locator('#readerDoc a.mdpage:has-text("the package")').click();
    await expect(page.locator("#readerPath")).toHaveText("catalog/servers/README.md");
  });

  test("UC-reader-3: the docs repos list topics with status and search the full text", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator('.seg [data-repo="infra"]').click();
    await unfold(page);
    const row = page.locator('.rrow[data-path="topics/web-shop.md"]');
    await expect(row).toContainText("The shop, live on the test server");
    await expect(row.locator(".rstat")).toHaveText("active");
    await page.locator("#readerSearch").fill("zanzibar");
    await expect(page.locator("#readerHits .rrow")).toHaveCount(1);
    await page.locator("#readerHits .rrow").click();
    await expect(page.locator("#readerPath")).toHaveText("infra/topics/web-shop/design.md");
    await page.locator('#readerDoc a.mdpage:has-text("the topic")').click();
    await expect(page.locator("#readerPath")).toHaveText("infra/topics/web-shop.md");
  });

  test("UC-reader-4: the docs button of a topic opens its doc page, Files stays a tab", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await expect(page.locator(isPhone(page) ? "#filesChip" : "#tabFiles")).toBeVisible();
    await page.locator("#docChip").click();
    await expect(page.locator("#readerPath")).toHaveText("infra/topics/web-shop.md");
    await expect(page.locator("#readerDoc")).toContainText("Web shop");
    await page.locator("#readerBack").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await sideView(page, "files");
    await expect(page.locator("#filesPanel")).toBeVisible();
  });

  test("UC-reader-5: Ask to change this drafts a request in Chat that names the file", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await unfold(page);
    await page.locator('.rrow[data-path="house-rules/package.yaml"]').click();
    await toList(page);
    await page.locator('.rrow.kid[data-path="house-rules/instructions.md"]').click();
    await expect(page.locator("#askChange")).toHaveText("Ask to change this");
    await page.locator("#askChange").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator("#msgbox")).toHaveValue(/catalog\/house-rules\/instructions\.md/);
    const sent = await (await page.request.get("/api/threads/9/events")).json();
    expect(JSON.stringify(sent)).not.toContain("instructions.md");
    await page.locator("#brand").click();
    await page.locator('.seg [data-repo="infra"]').click();
    await unfold(page);
    await page.locator('.rrow[data-path="topics/ci.md"]').click();
    await expect(page.locator("#askChange")).toHaveText("Ask to change this");
    await page.locator("#askChange").click();
    await expect(page.locator("#msgbox")).toHaveValue(/infra\/topics\/ci\.md/);
  });

  test("UC-reader-8: sections start folded, unfold on a click, stay open after a reload, and open by themselves around the page shown", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    const fold = page.locator('[data-section="development"] .rfold');
    await expect(fold).toHaveAttribute("aria-expanded", "false");
    await fold.click();
    await expect(page.locator('[data-section="development"] .rrow').first()).toBeVisible();
    await page.reload();
    await expect(page.locator("#crumb")).toContainText("rabbit");
    await page.locator("#brand").click();
    await expect(page.locator('[data-section="development"] .rfold')).toHaveAttribute("aria-expanded", "true");
    await page.locator('[data-section="development"] .rfold').click();
    await expect(page.locator('[data-section="development"] .rrow')).toHaveCount(0);
    await page.locator('[data-section="agents"] .rfold').click();
    await page.locator('.rrow[data-path="house-rules/package.yaml"]').click();
    await toList(page);
    await page.locator("#readerSearch").fill("ssh");
    await page.locator('#readerHits .rrow[data-path="servers/skills/ssh/SKILL.md"]').click();
    await toList(page);
    await page.locator("#readerSearch").fill("");
    await expect(page.locator('[data-section="development"] .rfold')).toHaveAttribute("aria-expanded", "true");
  });

  test("UC-reader-6: Refresh re-reads the packages and pulls a docs repo", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator("#readerRefresh").click();
    await expect(page.locator("#readerNote")).toHaveText("Reloaded");
    await page.locator('.seg [data-repo="infra"]').click();
    await page.locator("#readerRefresh").click();
    await expect(page.locator("#readerNote")).toHaveText("Already up to date");
  });

  test("UC-reader-7: a skill page shows its name and description as a header, search finds a package by its description", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator("#readerSearch").fill("backups");
    await expect(page.locator("#readerHits .rrow")).toHaveCount(1);
    await expect(page.locator("#readerHits .rrow b")).toHaveText("Server administration");
    await page.locator("#readerSearch").fill("zanzibar");
    await page.locator('#readerHits .rrow[data-path="servers/skills/ssh/SKILL.md"]').click();
    await expect(page.locator("#readerFront .rstat")).toHaveText("ssh");
    await expect(page.locator("#readerFront .rsum")).toHaveText("Run commands on a server over SSH, read only by default.");
    await expect(page.locator("#readerFront .rtitle")).toHaveCount(0);
    await expect(page.locator("#readerDoc .md")).toContainText("SSH: commands on a server");
    await expect(page.locator("#readerDoc")).not.toContainText("description:");
  });
});
