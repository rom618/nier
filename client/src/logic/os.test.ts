import { describe, expect, it } from "vitest";
import { holdsSlotNumbers, keyLabel } from "./os";

describe("the keys of a Mac", () => {
  it.each([
    ["Ctrl K, g", "Cmd K, g"],
    ["Ctrl Z, Ctrl Shift Z", "Cmd Z, Cmd Shift Z"],
    ["Alt, Ctrl", "Option, Cmd"],
    ["Alt Shift 1 - 0", "Option Shift 1 - 0"],
    ["Ctrl C", "Ctrl C"],
    ["Ctrl C. Ctrl Ctrl-like Altitude", "Ctrl C. Cmd Cmd-like Altitude"],
  ])("names %s", (other, mac) => {
    expect(keyLabel(other, true)).toBe(mac);
    expect(keyLabel(other, false)).toBe(other);
  });

  it("holds Cmd like Ctrl for the slot numbers, on a Mac only", () => {
    expect([holdsSlotNumbers("Control", false), holdsSlotNumbers("Meta", false), holdsSlotNumbers("Meta", true), holdsSlotNumbers("Alt", true)]).toEqual([true, false, true, false]);
  });
});
