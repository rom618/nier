import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { FullResult, Reporter } from "@playwright/test/reporter";
import { FOUND } from "./walk";

const KNOWN = join(import.meta.dirname, "walk-known.json");

/** The run fails on a text the pseudo language did not write and `walk-known.json` does not hold, and on nothing else: the specs that read raw attributes fail in this mode. `NIER_WALK=update` rewrites the list. */
export default class WalkReporter implements Reporter {
  onBegin() {
    rmSync(FOUND, { force: true });
  }

  async onEnd(): Promise<{ status: FullResult["status"] }> {
    const walked = existsSync(FOUND);
    const found = (walked ? readFileSync(FOUND, "utf8").trim().split("\n") : []).map((line) => JSON.parse(line) as { where: string; text: string }).filter((f) => f.where !== "walked");
    const sent = [...new Set(found.filter((f) => f.where === "sent to the server").map((f) => f.text))];
    const texts = [...new Set(found.filter((f) => f.where !== "sent to the server").map((f) => f.text))].sort();
    const known = JSON.parse(readFileSync(KNOWN, "utf8")) as string[];
    if (process.env.NIER_WALK === "update") writeFileSync(KNOWN, `${JSON.stringify(texts, null, 1)}\n`);
    const fresh = process.env.NIER_WALK === "update" ? [] : texts.filter((t) => !known.includes(t));
    for (const t of fresh) console.log(`walk: not translated: ${JSON.stringify(t)} (${found.find((f) => f.text === t)!.where})`);
    for (const s of sent) console.log(`walk: a translated label was sent to the server: ${s}`);
    console.log(`walk: ${texts.length} texts not translated, ${fresh.length} new, ${known.filter((t) => !texts.includes(t)).length} of the list not seen`);
    rmSync(FOUND, { force: true });
    return { status: walked && !fresh.length && !sent.length ? "passed" : "failed" };
  }
}
