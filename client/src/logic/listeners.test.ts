import { describe, expect, it } from "vitest";
import type { SignalRow } from "../api/types";
import { listener } from "../../e2e/listeners-data";
import { buttonState, didWords, draftOf, fieldError, lastCallWords, proposalFacts, reproved, statusWords, ticked, toInput } from "./listeners";

const row = (id: number, patch: Partial<SignalRow>): SignalRow => ({ id, ts: 0, summary: "", state: "sent", ...patch });

describe("listeners", () => {
  it("UC-listener-10: the tick is on for a command, off for a webhook, never for a file or a command effect", () => {
    expect(ticked(draftOf(null, "command"))).toBe(true);
    expect(ticked(draftOf(null, "webhook"))).toBe(false);
    expect(ticked({ ...draftOf(null, "file"), with_text: true })).toBe(false);
    expect(ticked({ ...draftOf(null, "command"), effect: "command" })).toBe(false);
  });

  it("UC-listener-11: an edit keeps what the form does not show", () => {
    const was = listener(1, "a", { proof: "pasted", check: { header: "X-Sig", kind: "sha256", text: "{body}" }, field: "status", field_values: ["a, b"] });
    expect(toInput(draftOf(was), was)).toMatchObject({ proof: "pasted", check: was.check });
    expect(reproved(was, "given", null)).toMatchObject({ field_values: ["a, b"], proof: "given", check: null });
    const file = listener(2, "b", { source: "file" });
    expect(toInput({ ...draftOf(file), source: "webhook" }, file)).toMatchObject({ proof: "given", check: null, target: null });
  });

  it("UC-listener-12: signals sent in one message point at one another", () => {
    const rows = [row(3, { event_id: 2 }), row(2, { event_id: 2 }), row(1, { event_id: 2 })];
    expect(didWords(rows, 0, false)).toEqual({ text: "Prompt sent with the signals below", open: 2 });
    expect(didWords(rows, 2, false)).toEqual({ text: "Sent with the one above" });
    expect(didWords([row(4, { state: "failed", exit_code: 2, result: "a\nno space left\n" })], 0, false)).toEqual({ text: "Command failed, exit 2", sub: "no space left" });
  });

  it("UC-listener-13: the field at fault and the note of the last call", () => {
    expect(fieldError("check.text: the signed text")).toEqual({ field: "check.text", why: "The signed text" });
    expect(fieldError("this topic is not active")).toEqual({ field: "", why: "this topic is not active" });
    const called = listener(1, "a", { last_call: 1, last_call_note: "Refused: the signature is wrong" });
    expect(lastCallWords(called, 1)).toContain(", refused: the signature is wrong");
    expect(lastCallWords({ ...called, last_call_note: null, proof_seen: "X-Hub-Signature-256" }, 1)).toContain(", checked by X-Hub-Signature-256");
    expect(lastCallWords({ ...called, last_call_note: "Signal received", proof_seen: "X-Hub-Signature-256" }, 1)).toContain(", checked by X-Hub-Signature-256");
    expect(lastCallWords({ ...called, last_call_note: "Signal received" }, 1)).toContain(", signal received");
  });

  it("UC-listener-17: a webhook whose outside port cannot be used is not shown as working", () => {
    const taken = { port_error: "Port 7343 is taken" };
    expect(statusWords(listener(1, "a", taken), 1)).toEqual({ dot: "bad", text: "Not reachable from outside", tone: "bad", sub: "Port 7343 is taken" });
    expect(statusWords(listener(1, "a", { ...taken, status: "running" }), 1).dot).toBe("bad");
    expect(statusWords(listener(1, "a", { ...taken, status: "off" }), 1).text).toBe("Off");
    expect(statusWords(listener(1, "a"), 1).text).toBe("Listening");
    expect(buttonState([listener(1, "a", taken), listener(2, "b")])).toEqual({ count: 1, word: "failing", tone: "bad" });
    expect(buttonState([listener(1, "a", { ...taken, status: "off" })]).tone).toBeNull();
  });

  it("UC-listener-15: a card says what is new, and before and after what changes", () => {
    const now = toInput({ ...draftOf(null, "command"), name: "Page", command: "curl x", prompt: "Look." }, null);
    expect(proposalFacts({ now }).map((f) => [f.label, f.now?.code ?? f.now?.words])).toEqual([["Listens to", "curl x"], ["Does", "Look."], ["The agent reads", "What is received"]]);
    const changed = proposalFacts({ before: now, now: { ...now, target: "curl y" } });
    expect(changed.map((f) => [f.label, f.before?.code, f.now?.code])).toEqual([["Listens to", "curl x", "curl y"], ["Does", undefined, "Look."], ["The agent reads", undefined, undefined]]);
  });
});
