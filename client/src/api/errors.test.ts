import { afterAll, afterEach, describe, expect, it, vi } from "vitest";
import { use } from "../lang";
import fr from "../lang/fr";
import { request } from "./client";

const refused = (body: unknown) => vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify(body), { status: 409 })));
const why = () => request("GET", "/api/topics").catch((e: Error) => e.message);
const slot = { error: "slot 2 is pinned", said: { text: "slot 2 is pinned", key: "slot {slot} is pinned", args: { slot: 2 } } };

afterEach(() => vi.unstubAllGlobals());
afterAll(() => use("en"));

describe("a refusal of the server", () => {
  it("is said in French, with its values, and stays English in an English window", async () => {
    refused(slot);
    expect(await why()).toBe("slot 2 is pinned");
    use("fr", fr);
    refused(slot);
    expect(await why()).toBe("l’emplacement 2 est épinglé");
    refused({ error: "computer-only", hint: "Do this at the computer" });
    expect(await why()).toBe("réservé à l’ordinateur (Fais-le sur l’ordinateur)");
    refused({ error: "data.id must be an item id" });
    expect(await why()).toBe("data.id must be an item id");
  });
});
