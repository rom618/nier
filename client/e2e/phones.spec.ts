import { type Page, expect, test } from "@playwright/test";
import { post, start } from "./helpers";

const DAY = 86_400_000;
const list = () => [
  { id: 1, name: "Kitchen phone", created: Date.now() - 17 * DAY, last_seen: Date.now() - 5 * 60_000 },
  { id: 2, name: "Old phone", created: Date.now() - 39 * DAY, last_seen: Date.now() - 26 * DAY },
  { id: 3, name: "Travel phone", created: Date.now() - 9 * DAY, last_seen: Date.now() - 4 * DAY, refused_at: Date.now() - 2 * DAY, refused_from: "desk-2" },
];

async function settings(page: Page, phones: { on?: boolean; os?: string; list?: unknown[]; ttl?: number } = {}) {
  await start(page);
  await post(page, "/dev/phones", phones);
  await page.locator("#gear").click();
  await expect(page.locator("#phones")).toBeVisible();
}

const row = (page: Page, name: string) => page.locator("#phones .setrow", { hasText: name });

test.describe("phones", () => {
  test("UC-phone-1: Settings lists the phones; a refused one says when and from where", async ({ page }) => {
    await settings(page, { list: list() });
    await expect(row(page, "Kitchen phone")).toContainText("Used 5 min ago, added ");
    await expect(row(page, "Travel phone").locator(".tag.bad")).toHaveText("refused");
    await expect(row(page, "Travel phone")).toContainText("from desk-2. Yours? Remove it, then add it again.");
    await expect(row(page, "Kitchen phone").locator(".tag")).toHaveCount(0);
  });

  test("UC-phone-2: Remove asks once, Keep leaves the phone, the second Remove cuts it", async ({ page }) => {
    await settings(page, { list: list() });
    const old = row(page, "Old phone");
    await old.getByRole("button", { name: "Remove" }).click();
    await expect(old).toContainText("Its agents keep working");
    await old.getByRole("button", { name: "Keep" }).click();
    await expect(old).not.toContainText("Its agents keep working");
    await old.getByRole("button", { name: "Remove" }).click();
    await old.getByRole("button", { name: "Remove" }).click();
    await expect(row(page, "Old phone")).toHaveCount(0);
    await expect(row(page, "Kitchen phone")).toHaveCount(1);
  });

  test("UC-phone-3: a phone and a read-only view have no Phones section", async ({ page }) => {
    for (const me of [{ phone: true }, { read_only: true }]) {
      await start(page, { me });
      await page.locator("#gear").click();
      await expect(page.locator("#setServer")).toContainText("Server running");
      await expect(page.locator("#v-settings")).not.toContainText("Phone access");
    }
  });

  test("UC-phone-4: Add a phone shows a code that counts down, its warning, and a new one replaces it", async ({ page }) => {
    await settings(page);
    await expect(page.locator("#phones")).toContainText("No phone yet. Read, answer and write from your phone.");
    await page.locator("#addPhoneBtn").click();
    const dialog = page.locator("#addPhone");
    const code = dialog.getByRole("img", { name: "Code to scan" });
    await expect(dialog).toContainText(/Works once, for (5:00|4:\d\d) more\. Tailscale must be on\./);
    await expect(dialog).toContainText("Whoever holds the phone unlocked can give your agents orders.");
    const first = await code.getAttribute("src");
    await expect(dialog).toContainText("for 4:58 more", { timeout: 5000 });
    await dialog.getByRole("button", { name: "New code" }).click();
    await expect(code).not.toHaveAttribute("src", first!);
    await expect(dialog).toContainText(/for (5:00|4:59) more/);
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
  });

  test("UC-phone-5: at 0:00 the code is hidden and New code brings another", async ({ page }) => {
    await settings(page, { ttl: 3000 });
    await page.locator("#addPhoneBtn").click();
    const dialog = page.locator("#addPhone");
    await expect(dialog.getByRole("img", { name: "Code to scan" })).toBeVisible();
    await expect(dialog).toContainText("This code no longer works", { timeout: 6000 });
    await expect(dialog.getByRole("img", { name: "Code to scan" })).toHaveCount(0);
    await expect(dialog.getByRole("button", { name: "Copy the link" })).toHaveCount(0);
    await post(page, "/dev/phones", { ttl: 300_000 });
    await dialog.getByRole("button", { name: "New code" }).click();
    await expect(dialog.getByRole("img", { name: "Code to scan" })).toBeVisible();
  });

  test("UC-phone-12: the steps are those of the system the server runs on, and a Mac has none yet", async ({ page }) => {
    await settings(page, { on: false, os: "windows" });
    await page.locator("#addPhoneBtn").click();
    const dialog = page.locator("#addPhone");
    await expect(dialog.locator(".phsteps li")).toHaveCount(4);
    await expect(dialog).toContainText("Add two lines to %USERPROFILE%\\.config\\nier\\nier.env");
    await expect(dialog).toContainText("nier service restart nier");
    await expect(dialog).not.toContainText("systemctl");
    await settings(page, { on: false, os: "macos" });
    await page.locator("#addPhoneBtn").click();
    await expect(dialog).toContainText("Not set up on a Mac yet: a phone that comes through Tailscale is refused there today");
    await expect(dialog.locator(".phsteps")).toHaveCount(0);
    await expect(dialog.getByRole("button", { name: "Try again" })).toHaveCount(0);
  });

  test("UC-phone-6: with access off the window shows the four steps, then the code once it is on", async ({ page }) => {
    await settings(page, { on: false });
    await expect(page.locator("#phones")).toContainText("Off. Read, answer and write from your phone.");
    await page.locator("#addPhoneBtn").click();
    const dialog = page.locator("#addPhone");
    await expect(dialog.locator("h2")).toHaveText("Phone access is off");
    await expect(dialog.locator(".phsteps li")).toHaveCount(4);
    await expect(dialog).toContainText("tailscale serve --bg 7342");
    await expect(dialog).toContainText("systemctl --user restart nier");
    await post(page, "/dev/phones", { on: true });
    await dialog.getByRole("button", { name: "Try again" }).click();
    await expect(dialog.getByRole("img", { name: "Code to scan" })).toBeVisible();
    await dialog.getByRole("button", { name: "Close" }).click();
    await expect(page.locator("#phones")).toContainText("No phone yet.");
  });
});

test("UC-phone-11: the window says which phone connected and drops the code", async ({ page }) => {
  await settings(page);
  await page.locator("#addPhoneBtn").click();
  const dialog = page.locator("#addPhone");
  await expect(dialog.getByRole("img", { name: "Code to scan" })).toBeVisible();
  await post(page, "/dev/phones", { join: "Kitchen phone" });
  await expect(dialog.getByRole("status")).toContainText("Kitchen phone is connected");
  await expect(dialog.getByRole("img", { name: "Code to scan" })).toHaveCount(0);
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(row(page, "Kitchen phone")).toContainText("Used 1 min ago, added today");
  await page.locator("#addPhoneBtn").click();
  await expect(dialog.getByRole("img", { name: "Code to scan" })).toBeVisible();
});

const connectScreen = async (page: Page, code = "code0") => {
  await page.request.post("/dev/reset");
  await post(page, "/dev/phones", { code });
  await page.goto(`/#pair=${code}`);
  await expect(page.locator(".phs h2")).toHaveText("Connect this phone to Nier");
};

const connectAs = async (page: Page, name: string) => {
  await page.getByLabel("Name of this phone").fill(name);
  await page.getByRole("button", { name: "Connect" }).click();
};

test.describe("a phone connects", () => {
  test("UC-phone-7: the scanned link leaves the address bar at once; a name connects the phone, then Open Nier", async ({ page }) => {
    await connectScreen(page);
    expect(new URL(page.url()).hash).toBe("");
    await expect(page.locator(".phs")).toContainText("read, answer, write to agents");
    await expect(page.locator(".phs")).toContainText("run scripts, change settings");
    await expect(page.getByRole("button", { name: "Connect" })).toBeDisabled();
    await connectAs(page, "Kitchen phone");
    await expect(page.locator(".phs h2")).toHaveText("Connected");
    await expect(page.locator(".phs")).toContainText("tap Share, then Add to Home Screen");
    await page.getByRole("button", { name: "Open Nier" }).click();
    await expect(page.locator("#crumb")).toBeVisible();
  });

  test("UC-phone-8: each refusal of the computer has its sentence", async ({ page }) => {
    await connectScreen(page);
    const cases: [number, string, string][] = [
      [403, "it did not come through this computer's proxy", "The computer refused this phone: it did not come through this computer's proxy"],
      [404, "not found", "Phone access is off at the computer."],
      [400, "the phone needs a name", "Not connected: the phone needs a name"],
      [500, "Nier could not ask Tailscale about this phone: down", "Not connected: Nier could not ask Tailscale about this phone: down"],
    ];
    for (const [status, error, sentence] of cases) {
      await post(page, "/dev/phones", { refuse: { status, error } });
      await connectAs(page, "Kitchen phone");
      await expect(page.getByRole("alert")).toHaveText(sentence);
    }
    await page.route("**/auth/phone", (route) => route.abort());
    await connectAs(page, "Kitchen phone");
    await expect(page.getByRole("alert")).toHaveText("The computer does not answer. Check that Tailscale is on, then try again.");
    await page.unroute("**/auth/phone");
    await post(page, "/dev/phones", { refuse: { status: 401, error: "unauthorized" } });
    await connectAs(page, "Kitchen phone");
    await expect(page.locator(".phs h2")).toHaveText("This code no longer works");
    await expect(page.locator(".phs")).toContainText("At the computer, open Settings, then Add a phone.");
  });

  test("UC-phone-9: an old code offers to paste the new link", async ({ page }) => {
    await connectScreen(page);
    await post(page, "/dev/phones", { code: "newer" });
    await connectAs(page, "Kitchen phone");
    await expect(page.locator(".phs h2")).toHaveText("This code no longer works");
    const link = page.getByLabel("Or paste the new link");
    const connect = page.getByRole("button", { name: "Connect" });
    await link.fill("https://desk.example.ts.net/");
    await connect.click();
    await expect(page.getByRole("alert")).toHaveText("This is not a link from Add a phone.");
    await link.fill("https://desk.example.ts.net/#pair=stale");
    await connect.click();
    await expect(page.getByRole("alert")).toHaveText("That link no longer works either.");
    await link.fill("https://desk.example.ts.net/#pair=newer");
    await connect.click();
    await expect(page.locator(".phs h2")).toHaveText("Connected");
  });

  test("UC-phone-10: a link scanned while Nier is open goes to the connect screen", async ({ page }) => {
    await start(page);
    await page.goto("/#pair=code0");
    await expect(page.locator(".phs h2")).toHaveText("Connect this phone to Nier");
    expect(new URL(page.url()).hash).toBe("");
  });
});
