import { type Locator, type Page, expect, test } from "@playwright/test";
import { NOW, at, checked, drawn, held, listener, payments } from "./listeners-data";
import { isPhone, openTopic, post, start } from "./helpers";

test.use({ locale: "en-GB" });

const win = (page: Page) => page.locator("#listeners");
const row = (page: Page, name: string) => page.locator(`#listeners tr[data-listener="${name}"]`);
const sent = async (page: Page) => (await (await post(page, "/dev/listeners", {})).json()) as { sent: Record<string, unknown>[]; pasted: Record<string, string> };

async function open(page: Page) {
  if (isPhone(page) && (await page.locator("#listenersChip").isHidden())) {
    await page.locator("#more").click();
    await page.locator("#listenersMenu").click();
  } else await page.locator("#listenersChip").click();
  await expect(win(page)).toBeVisible();
}

async function begin(page: Page, data: Record<string, unknown> = {}, me?: { read_only: boolean }) {
  await page.clock.setFixedTime(NOW);
  await start(page, { me });
  await post(page, "/dev/listeners", data);
}

test.describe("listeners", () => {
  test("UC-listener-1: the button counts them and says what needs a look", async ({ page }) => {
    await begin(page);
    const chip = page.locator("#listenersChip");
    const dot = page.locator("#more .mdot");
    const shows = async (list: unknown[], words: string, tone: "none" | "attn" | "bad") => {
      await post(page, "/dev/listeners", { list });
      if (isPhone(page)) {
        await expect(chip).toBeHidden();
        await expect(dot).toHaveCount(tone === "none" ? 0 : 1);
        if (tone !== "none") await expect(dot).toHaveClass(tone === "bad" ? /bad/ : /^dot mdot$/);
      } else await expect(chip).toHaveText(words);
    };
    await shows([], "listeners", "none");
    await shows([listener(1, "a"), listener(2, "b"), listener(3, "c", { status: "off", off_by: "person" })], "listeners3", "none");
    await shows([listener(1, "a"), listener(2, "b", { status: "waiting", waiting: 1 })], "listeners1 waiting", "attn");
    await shows([listener(1, "a", { status: "waiting", waiting: 1 }), listener(2, "b", { status: "on_hold", held_by: "person" })], "listeners1 on hold", "attn");
    await shows([listener(1, "a", { status: "on_hold", held_by: "person" }), listener(2, "b", { status: "failing", fails: 3 })], "listeners1 failing", "bad");
  });

  test("UC-listener-2: a webhook added from the empty window, then connected in the three ways", async ({ page }) => {
    await begin(page);
    await open(page);
    await expect(win(page)).toContainText("Nier can wait for something, then prompt the agent or run a command.");
    await win(page).getByRole("button", { name: /When a webhook arrives/ }).click();
    await expect(win(page)).toContainText("Strangers may write part of what a site sends: tick only if you trust it.");
    await win(page).getByLabel("Name").fill("Pipeline of main");
    await win(page).getByLabel("Only when this field").fill("status");
    await win(page).getByLabel("is", { exact: true }).fill("failed, passed");
    await win(page).getByLabel(/^Prompt, to/).fill("Find the cause.");
    await expect(win(page).getByRole("checkbox")).not.toBeChecked();
    await win(page).getByRole("button", { name: "Add", exact: true }).click();

    await expect(win(page)).toContainText("How does the site prove itself?");
    expect((await sent(page)).sent[0]).toMatchObject({ name: "Pipeline of main", field: "status", field_values: ["failed", "passed"], with_text: false, proof: "given", target: null, every_min: null });
    await expect(win(page)).toContainText("http://127.0.0.1:7340/hook/5f0c9a7be2d14c01");
    const secret = win(page).getByRole("group", { name: "Secret" });
    await expect(secret).not.toContainText("example-secret");
    await secret.getByRole("button", { name: "Show" }).click();
    await expect(secret).toContainText("example-secret-1-not-a-real-one");
    await win(page).getByRole("button", { name: "New secret" }).click();
    await expect(secret).toContainText("example-secret-2-not-a-real-one");

    await win(page).getByRole("radio", { name: /It only takes an address/ }).click();
    await expect(win(page)).toContainText("Anyone who sees this address can send signals.");
    const address = win(page).getByRole("group", { name: "Address" });
    await expect(address).not.toContainText("c0ffee");
    await address.getByRole("button", { name: "Show" }).click();
    await expect(address).toContainText("/2c0ffee00");
    await win(page).getByRole("button", { name: "New address" }).click();
    await expect(address).toContainText("/3c0ffee00");
    await expect(win(page).getByRole("button", { name: "Set it by hand" })).toHaveCount(0);

    await win(page).getByRole("radio", { name: /It gives me a secret/ }).click();
    await win(page).getByPlaceholder("Paste it here").fill("example-pasted-secret");
    await win(page).getByRole("button", { name: "Save" }).click();
    await expect(win(page).getByPlaceholder("Saved. Paste here to replace it")).toHaveValue("");
    expect((await sent(page)).pasted["1"]).toBe("example-pasted-secret");
    await expect(win(page).getByRole("button", { name: /^New (secret|address)$/ })).toHaveCount(0);
    await win(page).getByRole("button", { name: "Done" }).click();
    await expect(row(page, "Pipeline of main")).toContainText("Webhook, then a prompt");
    await page.keyboard.press("Escape");
    await expect(win(page)).toHaveCount(0);
  });

  test("UC-listener-3: the form says what runs, what the agent reads, and what is wrong", async ({ page }) => {
    await begin(page);
    await open(page);
    await win(page).getByRole("button", { name: /When a command answers something new/ }).click();
    await expect(win(page)).toContainText("Nier runs this command every 5 min, as you.");
    await expect(win(page).getByRole("checkbox")).toBeChecked();
    await win(page).getByRole("button", { name: "Allow and add" }).click();
    await expect(win(page).locator("label", { hasText: "Name" }).getByRole("alert")).toHaveText("Is empty");
    await win(page).getByLabel("Name").fill("Payment page status");
    await win(page).getByRole("button", { name: "1 hour" }).click();
    await expect(win(page)).toContainText("Nier runs this command every 1 hour, as you.");

    await win(page).getByRole("button", { name: "A file" }).click();
    await expect(win(page).getByRole("checkbox")).toHaveCount(0);
    await expect(win(page)).toContainText("If the agent edits this file, it starts itself again.");
    await win(page).getByLabel("When this file appears or changes").fill("shop/stock.csv");
    await win(page).getByRole("button", { name: "Add", exact: true }).click();
    await expect(win(page).locator("label", { hasText: "When this file" }).getByRole("alert")).toHaveText("Give the whole path of the file");

    await win(page).getByLabel("When this file appears or changes").fill("/home/sam/shop/stock.csv");
    await win(page).getByRole("button", { name: "Run a command" }).click();
    await expect(win(page)).toContainText("If the command changes this file, it will run again.");
    await expect(win(page)).toContainText("Nier runs this command at each signal, as you.");
    await win(page).getByLabel("Command", { exact: true }).fill("/home/sam/shop/check-stock.sh");
    await win(page).getByRole("button", { name: "Allow and add" }).click();
    await expect(row(page, "Payment page status")).toContainText("File, then a command");
    expect((await sent(page)).sent[0]).toEqual({ name: "Payment page status", source: "file", target: "/home/sam/shop/stock.csv", every_min: null, field: null, field_values: null, effect: "command", effect_text: "/home/sam/shop/check-stock.sh", with_text: false, proof: null, check: null });
  });

  test("UC-listener-4: one row per listener, held, turned off, edited and removed", async ({ page }) => {
    await begin(page, { list: drawn(), hook: { url: "https://hooks.example.com", port: 7343, app_port: 7340, status: "open" } });
    await open(page);
    await expect(row(page, "Pipeline of main")).toContainText("Listening42 signals17 prompts14:02status = failed");
    await expect(row(page, "Review comments")).toContainText("On hold, 12 waitingBy the agent, since 13:40");
    await expect(row(page, "Review comments")).toContainText("15 signalsno prompt");
    await expect(row(page, "New price list")).toContainText("1 waitingThe agent is busy");
    await expect(row(page, "Shop deployed")).toContainText("Listeningnone");
    await expect(row(page, "Shop deployed")).toContainText("Yesterday 18:40JSON, 3 KB");
    await expect(row(page, "Old catalogue")).toContainText("Off");
    await expect(win(page)).toContainText("Webhooks from outside: https://hooks.example.com");

    const first = row(page, "Pipeline of main");
    await first.getByRole("button", { name: "Hold" }).click();
    await expect(first).toContainText("On holdBy you, since");
    await first.getByRole("button", { name: "Resume" }).click();
    await expect(first).toContainText("Listening");
    await row(page, "Old catalogue").getByRole("button", { name: "Turn on" }).click();
    await expect(row(page, "Old catalogue")).toContainText("Listening");
    await first.getByRole("button", { name: "More" }).click();
    for (const name of ["Edit", "Turn off", "Remove"]) {
      const onTop = await win(page)
        .getByRole("menuitem", { name })
        .evaluate((el) => {
          const box = el.getBoundingClientRect();
          return el.contains(document.elementFromPoint(box.left + 8, box.top + box.height / 2));
        });
      expect(onTop, name).toBe(true);
    }
    await win(page).getByRole("menuitem", { name: "Turn off" }).click();
    await expect(first).toContainText("Off");

    await first.getByRole("button", { name: "More" }).click();
    await win(page).getByRole("menuitem", { name: "Remove" }).click();
    await first.getByRole("button", { name: "Keep" }).click();
    await first.getByRole("button", { name: "More" }).click();
    await win(page).getByRole("menuitem", { name: "Remove" }).click();
    await first.getByRole("button", { name: "Remove" }).click();
    await expect(first).toHaveCount(0);

    await row(page, "Review comments").getByRole("button", { name: "More" }).click();
    await win(page).getByRole("menuitem", { name: "Edit" }).click();
    await expect(win(page).getByLabel("Name")).toHaveValue("Review comments");
    await win(page).getByLabel("is", { exact: true }).fill("created, edited");
    await win(page).getByRole("button", { name: "Save", exact: true }).click();
    await expect(row(page, "Review comments")).toBeVisible();
    expect((await sent(page)).sent[0]).toMatchObject({ field: "action", field_values: ["created", "edited"], proof: "given", effect_text: "Say what changed." });
    expect(await page.evaluate(() => document.querySelector("#listeners .mbox")!.scrollWidth - document.querySelector("#listeners .mbox")!.clientWidth)).toBeLessThanOrEqual(0);
  });

  test("UC-listener-5: the history of one on hold, one that answers and one that fails", async ({ page }) => {
    await begin(page, { list: [...drawn(), payments()], signals: { 2: held, 6: checked } });
    await open(page);
    await row(page, "Review comments").getByRole("button", { name: "Review comments" }).click();
    await expect(win(page).locator(".warnbox.hold")).toContainText("On hold, 12 waitingBy the agent, since 13:40. Nothing is sent.");
    await expect(win(page).locator(".hstat")).toContainText("a webhook, when action is created");
    await expect(win(page).locator(".hstat")).toContainText("15 signals, no prompt");
    await expect(win(page).locator("tbody tr")).toHaveCount(5);
    await expect(win(page)).toContainText("Read by the agent at 13:55");
    await expect(win(page)).toContainText("The last 1,000 are kept");
    await win(page).getByRole("button", { name: "9 more waiting" }).click();
    await expect(win(page).locator("tbody tr")).toHaveCount(13);
    await win(page).getByRole("button", { name: "Back to the listeners" }).click();

    await row(page, "Payment page status").getByRole("button", { name: "Payment page status" }).click();
    await expect(win(page).locator(".hstat")).toContainText("Listening, next check in 3 min");
    await expect(win(page)).toContainText("Prompt sent with the signal below");
    await expect(win(page)).toContainText("Sent with the one above");
    await expect(win(page)).toContainText('{"payments":"degraded"}');
    await expect(win(page)).toContainText("Kept for 30 days");
    await expect(win(page).getByRole("button", { name: "Address" })).toHaveCount(0);

    const error = "curl: (6) Could not resolve host: status.example.com";
    await post(page, "/dev/listeners", { list: [payments({ status: "failing", fails: 4, last_error: error, last_good: at(9, 12), next_check: at(15, 4) })] });
    await expect(win(page).locator(".warnbox")).toContainText(`The last 4 checks failed${error}`);
    await expect(win(page).locator(".hstat")).toContainText("Today 09:12");
    await expect(win(page).locator(".hstat")).toContainText("in 24 min");
    await win(page).locator(".warnbox").getByRole("button", { name: "Check now" }).click();
    await expect(win(page).locator(".warnbox")).toHaveCount(0);

    await win(page).getByRole("button", { name: "Open" }).first().click();
    await expect(win(page)).toHaveCount(0);
  });

  test("UC-listener-6: a proof set by hand after a refused call, and back to automatic", async ({ page }) => {
    const parcel = listener(1, "Parcel tracking", { last_call: at(13, 20), last_call_note: "Refused: no proof. Headers received: X-Acme-Signature, X-Acme-Time" });
    await begin(page, { list: [parcel] });
    await open(page);
    await row(page, "Parcel tracking").getByRole("button", { name: "Parcel tracking" }).click();
    await win(page).getByRole("button", { name: "Address" }).click();
    await win(page).getByRole("button", { name: "Set it by hand" }).click();
    await expect(win(page).locator(".warnbox")).toContainText("Last call refused: no known proofIt had the headers X-Acme-Signature, X-Acme-Time");
    await win(page).getByLabel("Header that holds the signature").fill("X-Acme-Signature");
    await win(page).getByLabel("What the site signs").fill("{time:X-Acme-Time}.{body}");
    await win(page).getByRole("button", { name: "Done" }).click();
    await expect(win(page)).toContainText("How does the site prove itself?");
    expect((await sent(page)).sent[0]).toMatchObject({ proof: "given", check: { header: "X-Acme-Signature", text: "{time:X-Acme-Time}.{body}", kind: "sha256" } });

    await win(page).getByRole("button", { name: "Set it by hand" }).click();
    await win(page).getByRole("button", { name: "Secret as is" }).click();
    await expect(win(page).getByLabel("What the site signs")).toHaveCount(0);
    await win(page).getByRole("button", { name: "Back to automatic" }).click();
    await expect(win(page)).toContainText("How does the site prove itself?");
    expect((await sent(page)).sent[1]).toMatchObject({ check: null });
  });

  test("UC-listener-7: the outside address and its three states", async ({ page }) => {
    await begin(page, { list: drawn() });
    await open(page);
    await expect(win(page)).toContainText("Webhooks from outside: not set");
    await win(page).getByRole("button", { name: "Set up" }).click();
    await expect(win(page)).toContainText("Closed");
    await expect(win(page)).toContainText("http://127.0.0.1:7343");
    await expect(win(page)).toContainText("Never lead it to port 7340:");
    await win(page).getByLabel("Your outside address").fill("http://hooks.example.com");
    await win(page).getByRole("button", { name: "Save" }).click();
    await expect(win(page).getByRole("alert")).toContainText("An https:// address");
    await win(page).getByLabel("Your outside address").fill("https://hooks.example.com");
    await win(page).getByRole("button", { name: "Save" }).click();
    await expect(win(page)).toContainText("Open, for webhooks only");
    await win(page).getByRole("button", { name: "Remove" }).click();
    await expect(win(page)).toContainText("Closed");
    await post(page, "/dev/listeners", { hook: { url: "https://hooks.example.com", port: 7343, app_port: 7340, status: "error", error: "Port 7343 is taken" } });
    await win(page).getByRole("button", { name: "Back to the listeners" }).click();
    await win(page).getByRole("button", { name: "Change" }).click();
    await expect(win(page)).toContainText("Port 7343 is taken");

    await post(page, "/dev/listeners", { hook: { url: null, port: 7343, app_port: 7999, status: "closed" } });
    await win(page).getByRole("button", { name: "Back to the listeners" }).click();
    await win(page).getByRole("button", { name: "Set up" }).click();
    await expect(win(page)).toContainText("Never lead it to port 7999:");
  });

  test("UC-listener-17: a port that cannot be used is said wherever the address is, and no row is green", async ({ page }) => {
    const taken = "Port 7343 is taken";
    await begin(page, { list: [listener(1, "Pipeline of main", { port_error: taken })], hook: { url: "https://hooks.example.com", port: 7343, app_port: 7340, status: "error", error: taken } });
    if (isPhone(page)) await expect(page.locator("#more .mdot")).toHaveClass(/bad/);
    else await expect(page.locator("#listenersChip")).toHaveText("listeners1 failing");
    await open(page);
    const first = row(page, "Pipeline of main");
    await expect(first).toContainText(`Not reachable from outside${taken}`);
    await expect(first.locator(".dot.ok")).toHaveCount(0);
    await expect(win(page).locator(".lsf")).toContainText(`https://hooks.example.com, cannot be used: ${taken}`);
    await first.getByRole("button", { name: "Pipeline of main" }).click();
    await expect(win(page).locator(".hstat")).toContainText("Not reachable from outside");
    await win(page).getByRole("button", { name: "Address" }).click();
    await expect(win(page).getByRole("alert")).toHaveText(`Cannot be used from outside: ${taken}`);
  });

  test("UC-listener-18: a pasted secret is deleted by another proof only once confirmed", async ({ page }) => {
    await begin(page, { list: [listener(1, "Parcel tracking", { proof: "pasted", secret_set: true })] });
    await open(page);
    await row(page, "Parcel tracking").getByRole("button", { name: "Parcel tracking" }).click();
    await win(page).getByRole("button", { name: "Address" }).click();
    const ask = win(page).getByRole("group", { name: "Delete the pasted secret?" });
    const other = win(page).getByRole("radio", { name: /It only takes an address/ });
    await other.click();
    await expect(ask).toContainText("The pasted secret will be deleted.");
    await ask.getByRole("button", { name: "Keep" }).click();
    await expect(ask).toHaveCount(0);
    expect((await sent(page)).sent).toEqual([]);
    await other.click();
    await ask.getByRole("button", { name: "Delete" }).click();
    await expect(win(page)).toContainText("Anyone who sees this address can send signals.");
    expect((await sent(page)).sent).toHaveLength(1);
    expect((await sent(page)).sent[0]).toMatchObject({ proof: "address" });
  });

  test("UC-listener-18: another source deletes a pasted secret only once confirmed", async ({ page }) => {
    await begin(page, { list: [listener(1, "Parcel tracking", { proof: "pasted", secret_set: true })] });
    await open(page);
    await row(page, "Parcel tracking").getByRole("button", { name: "More" }).click();
    await win(page).getByRole("menuitem", { name: "Edit" }).click();
    const ask = win(page).getByRole("group", { name: "Delete the pasted secret?" });
    const other = async () => {
      await win(page).getByRole("button", { name: "A command", exact: true }).click();
      await win(page).getByLabel("A signal is a new answer from").fill("curl https://example.com");
      await win(page).getByLabel(/^Prompt, to/).fill("Look.");
      await win(page).getByRole("button", { name: "Allow and save" }).click();
    };
    await other();
    await expect(ask).toContainText("The pasted secret will be deleted.");
    await ask.getByRole("button", { name: "Keep" }).click();
    await expect(ask).toHaveCount(0);
    await expect(win(page).getByRole("button", { name: "A webhook", exact: true })).toHaveAttribute("aria-pressed", "true");
    expect((await sent(page)).sent).toEqual([]);
    await other();
    await ask.getByRole("button", { name: "Delete" }).click();
    await expect(row(page, "Parcel tracking")).toBeVisible();
    expect((await sent(page)).sent).toHaveLength(1);
    expect((await sent(page)).sent[0]).toMatchObject({ source: "command" });
  });

  test("UC-listener-14: a merge of topics and its Undo are followed, though only the topics are said to change", async ({ page }) => {
    await begin(page, { list: [listener(1, "Pipeline of main")] });
    await open(page);
    await expect(row(page, "Pipeline of main")).toBeVisible();
    await post(page, "/dev/listeners", { list: [listener(1, "Pipeline of main"), listener(2, "Came with the merge")], merged: true });
    await expect(row(page, "Came with the merge")).toBeVisible();
    await post(page, "/dev/listeners", { list: [listener(1, "Pipeline of main")], merged: true });
    await expect(row(page, "Came with the merge")).toHaveCount(0);
  });

  test("UC-listener-8: a read-only view shows them without any action", async ({ page }) => {
    await begin(page, { list: [...drawn(), payments()], signals: { 6: checked } }, { read_only: true });
    await open(page);
    await expect(row(page, "Review comments")).toContainText("On hold, 12 waiting");
    await expect(win(page).getByRole("button", { name: /^(Add a listener|Hold|Resume|Turn on|More|Change|Set up)$/ })).toHaveCount(0);
    await row(page, "Payment page status").getByRole("button", { name: "Payment page status" }).click();
    await expect(win(page)).toContainText("Prompt sent");
    await expect(win(page).getByRole("button", { name: /^(Check now|Hold|Edit|Address)$/ })).toHaveCount(0);
  });
});

test("UC-listener-16: what an agent asks is shown in full before it is accepted", async ({ page }) => {
  await begin(page);
  const rule = { name: "Payment page", source: "command", target: "curl -fsS https://status.example.com/api/payments", every_min: 5, effect: "prompt", effect_text: "Say what changed.", with_text: true };
  const body = JSON.stringify({ verb: "propose-listener", data: { id: 3, before: { ...rule, every_min: 15 }, now: rule } });
  const item = { kind: "proposal", text: "Change listener: Payment page", short: "Change listener: Payment page", body, blocking: true, choices: [{ id: "accept", label: "Accept" }, { id: "refuse", label: "Refuse" }] };
  const { id } = (await (await post(page, "/dev/item", { topic_id: 5, item })).json()) as { id: number };
  const whole = async (card: Locator) => {
    await expect(card).toContainText("Before: This command, every 15 min");
    await expect(card).toContainText("Now: This command, every 5 min");
    await expect(card).toContainText("curl -fsS https://status.example.com/api/payments");
    await expect(card).toContainText("Sends the agent this promptSay what changed.");
    await expect(card).toContainText("The agent readsWhat is received");
  };
  await page.locator(isPhone(page) ? "#needChip" : "#todoBtn").click();
  const asked = page.locator(`#rb .ri[data-id="${id}"]`);
  await asked.locator('[data-act="exp"].chevb').click();
  await whole(asked.locator(`[data-listener-card="${id}"]`));
  // A short title shares its row with the answers: its words must not run under "note".
  expect(await asked.locator(".rtx").evaluate((e) => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(0);
  await expect(asked.locator("[data-preview]")).toHaveCount(0);
  await page.goto("/");
  await openTopic(page, "nier");
  await whole(page.locator(`#prompt [data-listener-card="${id}"]`));
});

for (const theme of ["light", "dark"] as const) {
  test.describe(`listeners, ${theme}`, () => {
    test.use({ colorScheme: theme });

    test("the window and the form", async ({ page }) => {
      await begin(page, { list: drawn(), hook: { url: "https://hooks.example.com", port: 7343, app_port: 7340, status: "open" } });
      await open(page);
      await expect(row(page, "Old catalogue")).toBeVisible();
      await expect(win(page)).toContainText("https://hooks.example.com");
      await expect(win(page).locator(".mbox")).toHaveScreenshot(`listeners-${theme}.png`);
      await win(page).getByRole("button", { name: "Add a listener" }).click();
      await page.locator("#listeners input").first().blur();
      await expect(win(page).locator(".mbox")).toHaveScreenshot(`listeners-add-${theme}.png`);
    });
  });
}
