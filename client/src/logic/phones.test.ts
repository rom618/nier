import { describe, expect, it } from "vitest";
import type { PhoneRow } from "../api/types";
import { accessLine, countdown, pairCodeOf, phoneLine, refusal } from "./phones";

const now = new Date(2026, 11, 29, 12, 0).getTime();
const day = (d: Date) => d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
const phone = (over: Partial<PhoneRow>): PhoneRow => ({ id: 1, name: "Kitchen phone", created: new Date(2026, 11, 12).getTime(), last_seen: now - 5 * 60000, refused_at: null, refused_from: null, ...over });

describe("a phone's line", () => {
  it("says when it was last used and when it was added", () => {
    expect(phoneLine(phone({}), now)).toBe(`Used 5 min ago, added ${day(new Date(2026, 11, 12))}`);
    expect(phoneLine(phone({ last_seen: now - 3 * 3600_000, created: now - 26 * 3600_000 }), now)).toBe("Used today, added yesterday");
    expect(phoneLine(phone({ last_seen: new Date(2026, 11, 3).getTime() }), now)).toContain(`Used ${day(new Date(2026, 11, 3))}, `);
  });

  it("says when and from where a refusal came, instead", () => {
    const refused_at = new Date(2026, 11, 27).getTime();
    expect(phoneLine(phone({ refused_at, refused_from: "desk-2" }), now)).toBe(`Refused ${day(new Date(2026, 11, 27))} from desk-2. Yours? Remove it, then add it again.`);
    expect(phoneLine(phone({ refused_at }), now)).toContain("from this computer, without the proxy.");
  });

  it("says whether access is on and whether there is a phone", () => {
    expect(accessLine({ os: "linux", on: true, phones: [] })).toBe("No phone yet. Read, answer and write from your phone.");
    expect(accessLine({ os: "linux", on: true, phones: [phone({})] })).toBe("Read, answer and write from your phone");
    expect(accessLine({ os: "linux", on: false, phones: [phone({})] })).toBe("Off. Read, answer and write from your phone.");
  });
});

it("counts a code down to nothing", () => {
  expect([300_000, 272_000, 271_001, 9_000, 1].map(countdown)).toEqual(["5:00", "4:32", "4:32", "0:09", "0:01"]);
  expect([0, -5000].map(countdown)).toEqual([null, null]);
});

it("takes the code from a link and from nothing else", () => {
  expect(pairCodeOf("#pair=0a1b")).toBe("0a1b");
  expect(pairCodeOf("  https://desk.example.ts.net/#pair=0a1b  ")).toBe("0a1b");
  expect(["", "#", "#pair=", "https://desk.example.ts.net/", "0a1b"].map(pairCodeOf)).toEqual([null, null, null, null, null]);
});

it("has a sentence for each refusal", () => {
  expect(refusal(401, "unauthorized")).toEqual({ expired: true });
  const why = (status: number | null, message: string) => (refusal(status, message) as { why: string }).why;
  expect(why(403, "it did not come through this computer's proxy")).toBe("The computer refused this phone: it did not come through this computer's proxy");
  expect(why(404, "not found")).toBe("Phone access is off at the computer.");
  expect(why(400, "the phone needs a name")).toBe("Not connected: the phone needs a name");
  expect(why(500, "Nier could not ask Tailscale about this phone: down")).toBe("Not connected: Nier could not ask Tailscale about this phone: down");
  expect(why(null, "")).toContain("The computer does not answer.");
});
