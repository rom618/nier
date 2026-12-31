import { afterAll, describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import { told, use } from "../lang";
import fr from "../lang/fr";
import { toldItem } from "./said";

const how = { text: "resumed from a summary", key: "resumed from a summary" };
const engine = { text: "Engine changed: Claude → Codex, resumed from a summary", key: "Engine changed: {from} → {to}, {how}", args: { from: "Claude", to: "Codex", how } };
const disk = "Disk almost full (1.2 GB left): Nier did not delete a/target (3.5 GB) because cargo (pid 7) is using it. Stop that build or delete the folder.";
const said = { text: { text: disk, key: "Disk almost full ({left} GB left): Nier did not delete {path} ({size} GB) because {user} is using it. Stop that build or delete the folder.", args: { left: 1.2, path: "a/target", size: 3.5, user: "cargo (pid 7)" } } };
const item: Item = { id: 1, kind: "later", text: disk, short: `${disk.slice(0, 80)}...`, topic_id: 1, thread_id: 1, blocking: false, created: 1, said };

afterAll(() => use("en"));

describe("a sentence the server wrote with values", () => {
  it("is said with its values in French, and stays as sent when nothing says it", () => {
    use("fr", fr);
    expect(told(engine, engine.text)).toBe("Moteur changé\u00a0: Claude → Codex, reprise à partir d’un résumé");
    expect(told(undefined, "kept as is")).toBe("kept as is");
    expect(told({ text: "gone", key: "a key no longer here" }, "gone")).toBe("gone");
  });
  it("turns an item of Nier into French and back", () => {
    use("fr", fr);
    const french = toldItem(item);
    expect(french.text).toContain("(1,2\u00a0Go libres)");
    expect(french.short.endsWith("...")).toBe(true);
    use("en");
    expect(toldItem(french)).toMatchObject({ text: item.text, short: item.short });
  });
});
