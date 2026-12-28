import { expect, test } from "@playwright/test";

test("with no topic yet, the first screen leads to the first one", async ({ page }) => {
  await page.request.post("/dev/reset");
  await page.request.post("/dev/no-topics");
  await page.goto("/");

  await expect(page.locator("#thread")).toContainText("A topic is one piece of work, with its own conversation and files.");
  const box = page.locator("#msgbox");
  await expect(box).toBeDisabled();
  await expect(box).toHaveAttribute("placeholder", "Create a topic first");
  await expect(page.locator("#send")).toBeDisabled();
  await expect(page.locator("#attachBtn")).toBeDisabled();

  const first = page.getByRole("button", { name: "Create your first topic" });
  await first.click();
  await expect(page.locator("#swq")).toHaveAttribute("placeholder", "Name the new topic");
  await page.keyboard.press("Escape");
  await expect(page.locator("#sw")).toHaveCount(0);

  await first.click();
  await page.locator("#swq").fill("garden");
  await page.locator("#swq").press("Enter");
  await page.locator("#newTopicCreate").click();

  await expect(page.locator("#crumb")).toContainText("garden");
  await expect(page.locator("#firstTopic")).toHaveCount(0);
  await expect(box).toBeEnabled();
  await expect(box).toHaveAttribute("placeholder", "Write to this thread");
});
