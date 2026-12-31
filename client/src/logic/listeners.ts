import type { Item, ListenerIn, ListenerView, SignalRow } from "../api/types";
import { type PlainKey, known, language, t, tn } from "../lang";
import { timeText } from "./format";
import { dayLabel, nearDay } from "./events";

export type Tone = "bad" | "attn" | null;

export interface ButtonState {
  count: number;
  word: "" | "failing" | "on hold" | "waiting";
  tone: Tone;
}

export function buttonState(list: ListenerView[]): ButtonState {
  const many = (status: ListenerView["status"]) => list.filter((l) => l.status === status).length;
  const failing = list.filter((x) => x.status === "failing" || unreachable(x)).length;
  if (failing) return { count: failing, word: "failing", tone: "bad" };
  const held = many("on_hold");
  if (held) return { count: held, word: "on hold" satisfies PlainKey, tone: "attn" };
  const waiting = many("waiting");
  if (waiting) return { count: waiting, word: "waiting", tone: "attn" };
  return { count: list.length, word: "", tone: null };
}

export const clock = (ts: number) => timeText(ts, { hour: "2-digit", minute: "2-digit" });

export const dayAndClock = (ts: number, now: number) => `${dayLabel(ts, now)} ${clock(ts)}`;

/** `inside` a sentence, where French writes "hier" without its capital. */
export function shortWhen(ts: number, now: number, inside = false): string {
  const near = nearDay(ts, now);
  if (near === "today") return clock(ts);
  if (near !== "yesterday") return dayLabel(ts, now);
  return inside ? t("Yesterday {time}##inside", { time: clock(ts) }) : t("Yesterday {time}", { time: clock(ts) });
}

export function nextCheck(at: number, now: number): string {
  const minutes = Math.ceil((at - now) / 60_000);
  return minutes > 0 ? t("in {minutes} min", { minutes }) : t("now");
}

export const signalCount = (n: number) => (n === 0 ? t("none") : tn(n, "1 signal", "{n} signals"));

export function actionCount(l: ListenerView): string {
  const { prompts, runs } = l.today;
  if (l.effect === "command") return runs === 0 ? t("no run") : tn(runs, "1 run", "{n} runs");
  return prompts === 0 ? t("no prompt") : tn(prompts, "1 prompt", "{n} prompts");
}

export const todayLine = (l: ListenerView) => (l.today.signals === 0 ? t("no signal") : `${signalCount(l.today.signals)}, ${actionCount(l)}`);

const KINDS: Record<string, PlainKey> = {
  "webhook prompt": "Webhook, then a prompt",
  "webhook command": "Webhook, then a command",
  "command prompt": "Command, then a prompt",
  "command command": "Command, then a command",
  "file prompt": "File, then a prompt",
  "file command": "File, then a command",
};

export const kindWords = (l: ListenerView) => t(KINDS[`${l.source} ${l.effect}`]);

export interface StatusWords {
  dot: "ok" | "attn" | "bad" | "hollow";
  text: string;
  tone?: "attn" | "bad" | "muted";
  sub?: string;
}

const FAILS_BEFORE_FAILING = 3;

export const checksFailed = (l: ListenerView) => l.fails >= FAILS_BEFORE_FAILING;

export function heldWords(l: ListenerView, now: number): string | undefined {
  if (!l.held_at) return undefined;
  const when = shortWhen(l.held_at, now, true);
  return l.held_by === "agent" ? t("By the agent, since {when}", { when }) : t("By you, since {when}", { when });
}

/** A webhook the outside cannot reach is not shown as working. */
const unreachable = (l: ListenerView) => !!l.port_error && (l.status === "listening" || l.status === "running");

export function statusWords(l: ListenerView, now: number): StatusWords {
  if (!unreachable(l)) return engineWords(l, now);
  return { dot: "bad", text: t("Not reachable from outside"), tone: "bad", sub: portWords(l.port_error!) };
}

function engineWords(l: ListenerView, now: number): StatusWords {
  switch (l.status) {
    case "off":
      return { dot: "hollow", text: t("Off##listener"), tone: "muted", sub: l.off_by === "agent" ? t("By the agent") : undefined };
    case "topic_paused":
      return { dot: "hollow", text: t("Paused"), tone: "muted", sub: t("The topic or its conversation is paused") };
    case "needs_secret":
      return { dot: "attn", text: t("Needs its secret"), tone: "attn", sub: t("Paste the one the site gave") };
    case "on_hold":
      return { dot: "attn", text: l.waiting ? t("On hold, {count} waiting", { count: l.waiting }) : t("On hold"), tone: "attn", sub: heldWords(l, now) };
    case "failing":
      return { dot: "bad", text: t("Failing"), tone: "bad", sub: checksFailed(l) ? t("The last {count} checks failed", { count: l.fails }) : t("The last command failed") };
    case "waiting":
      return { dot: "attn", text: t("{count} waiting", { count: l.waiting }), sub: l.reason ? known(l.reason) : undefined };
    case "running":
      return { dot: "ok", text: l.effect === "command" ? t("Running") : t("Sending") };
    case "listening":
      return { dot: "ok", text: t("Listening") };
  }
}

export function holdLine(l: ListenerView, now: number): string {
  const when = l.held_at ? shortWhen(l.held_at, now, true) : "";
  if (l.effect === "command") return l.held_by === "agent" ? t("By the agent, since {when}. Nothing is run.", { when }) : t("By you, since {when}. Nothing is run.", { when });
  return l.held_by === "agent" ? t("By the agent, since {when}. Nothing is sent.", { when }) : t("By you, since {when}. Nothing is sent.", { when });
}

export function switchOf(l: ListenerView): { label: "Turn on" | "Resume" | "Hold"; to: "on" | "hold" } {
  if (l.off_by) return { label: "Turn on" satisfies PlainKey, to: "on" };
  return l.held_by ? { label: "Resume" satisfies PlainKey, to: "on" } : { label: "Hold" satisfies PlainKey, to: "hold" };
}

const lowerFirst = (text: string) => (/^[A-Z][a-z ]/.test(text) ? text[0].toLowerCase() + text.slice(1) : text);

const SIGNS = /\. This site signs its calls: it can be checked$/;

/** What the server noted of a call: the sentences with a value are read back from their English. */
export function noteWords(note: string): string {
  if (SIGNS.test(note)) return `${noteWords(note.replace(SIGNS, ""))}. ${t("This site signs its calls: it can be checked")}`;
  let found = /^Refused: the header (.+) is missing$/.exec(note);
  if (found) return t("Refused: the header {name} is missing", { name: found[1] });
  found = /^Refused: no proof\. Headers received: (.+)$/.exec(note);
  if (found) return t("Refused: no proof. Headers received: {names}", { names: found[1] });
  found = /^No signal: this body \((.+)\) has no fields to look at$/.exec(note);
  if (found) return t("No signal: this body ({kind}) has no fields to look at", { kind: found[1] });
  found = /^No signal: (.+) is absent$/.exec(note);
  if (found) return t("No signal: {field} is absent", { field: found[1] });
  found = /^No signal: (.+) is not one of the values$/.exec(note);
  if (found) return t("No signal: {field} is not one of the values", { field: found[1] });
  return known(note);
}

export function portWords(error: string): string {
  let found = /^Port (\d+) is taken$/.exec(error);
  if (found) return t("Port {port} is taken", { port: found[1] });
  found = /^Port (\d+) cannot be opened: (.+)$/s.exec(error);
  if (found) return t("Port {port} cannot be opened: {why}", { port: found[1], why: found[2] });
  found = /^Port (\d+) stopped: (.+)$/s.exec(error);
  return found ? t("Port {port} stopped: {why}", { port: found[1], why: found[2] }) : error;
}

/** A summary the server wrote itself: "answered", or a size at its end. Any other is what was received. */
export function summaryWords(summary: string): string {
  if (summary === "answered") return known(summary);
  return summary.replace(/(^|, )([\d.]+) (bytes|KB|MB)$/, (_, before: string, size: string, unit: string) => {
    const n = language() === "en" ? size : size.replace(".", ",");
    return before + (unit === "bytes" ? t("{n} bytes", { n }) : unit === "KB" ? t("{n} KB", { n }) : t("{n} MB", { n }));
  });
}

export function lastCallWords(l: ListenerView, now: number): string {
  if (!l.last_call) return t("None yet##call");
  const seen = l.proof_seen === "address" ? t("right address") : l.proof_seen ? t("checked by {by}", { by: l.proof_seen }) : "";
  // "Signal received" is the plain good call: how it was checked says more.
  const note = l.last_call_note && !(seen && l.last_call_note === "Signal received") ? lowerFirst(noteWords(l.last_call_note)) : seen;
  return note ? `${shortWhen(l.last_call, now)}, ${note}` : shortWhen(l.last_call, now);
}

export function callDot(l: ListenerView): StatusWords["dot"] {
  if (l.last_call_note?.startsWith("Refused")) return "bad";
  if (l.status === "needs_secret") return "attn";
  return l.last_call ? "ok" : "hollow";
}

export interface Refusal {
  title: string;
  headers: string[];
  text?: string;
}

export function refusalOf(l: ListenerView): Refusal | null {
  const note = l.last_call_note;
  if (!note?.startsWith("Refused")) return null;
  const unknown = /^Refused: no proof\. Headers received: (.+)$/.exec(note);
  if (unknown) return { title: t("Last call refused: no known proof"), headers: unknown[1].split(", ") };
  return { title: t("Last call refused"), headers: [], text: noteWords(note).replace(/^[^:]+: /, "") };
}

export const signalText = (l: ListenerView, row: SignalRow) => (l.source === "command" && row.body ? row.body.trim() : summaryWords(row.summary));

export interface Did {
  text: string;
  sub?: string;
  open?: number;
}

function sentWords(rows: SignalRow[], i: number): Did {
  const event = rows[i].event_id;
  if (event === null || event === undefined) return { text: t("Prompt sent") };
  if (rows[i - 1]?.event_id === event) return { text: t("Sent with the one above") };
  let below = 0;
  while (rows[i + 1 + below]?.event_id === event) below++;
  if (below === 0) return { text: t("Prompt sent"), open: event };
  return { text: below === 1 ? t("Prompt sent with the signal below") : t("Prompt sent with the signals below"), open: event };
}

/** What became of the signal at `i` of rows listed newest first. */
export function didWords(rows: SignalRow[], i: number, held: boolean): Did {
  const row = rows[i];
  switch (row.state) {
    case "waiting":
      return { text: held ? t("Kept, waiting") : t("Waiting##signal") };
    case "sending":
      return { text: t("Sending") };
    case "sent":
      return sentWords(rows, i);
    case "running":
      return { text: t("Running") };
    case "done":
      return { text: t("Command ended well") };
    case "failed": {
      const code = row.exit_code;
      return { text: code === null || code === undefined ? t("Command failed") : t("Command failed, exit {code}", { code }), sub: row.result?.trim().split("\n").pop() };
    }
    case "read":
      return { text: row.acted_at ? t("Read by the agent at {time}", { time: clock(row.acted_at) }) : t("Read by the agent") };
    default:
      return { text: t("Not known: Nier restarted meanwhile") };
  }
}

export type Source = "webhook" | "command" | "file";

export interface Draft {
  name: string;
  source: Source;
  command: string;
  file: string;
  every_min: number;
  field: string;
  values: string;
  effect: "prompt" | "command";
  prompt: string;
  run: string;
  /** Null until the person ticks or unticks. */
  with_text: boolean | null;
}

export function draftOf(l: ListenerView | null, source: Source = "webhook"): Draft {
  const was = (l?.source as Source) ?? source;
  const effect = (l?.effect as Draft["effect"]) ?? "prompt";
  return {
    name: l?.name ?? "",
    source: was,
    command: was === "command" ? (l?.target ?? "") : "",
    file: was === "file" ? (l?.target ?? "") : "",
    every_min: l?.every_min ?? 5,
    field: l?.field ?? "",
    values: l?.field_values?.join(", ") ?? "",
    effect,
    prompt: effect === "prompt" ? (l?.effect_text ?? "") : "",
    run: effect === "command" ? (l?.effect_text ?? "") : "",
    with_text: l && effect === "prompt" && was !== "file" ? l.with_text : null,
  };
}

export const tickOffered = (d: Draft) => d.effect === "prompt" && d.source !== "file";

export const ticked = (d: Draft) => tickOffered(d) && (d.with_text ?? d.source === "command");

/** A webhook keeps the way it proves itself, which the form does not show. */
export function toInput(d: Draft, was: ListenerView | null): ListenerIn {
  const webhook = d.source === "webhook";
  const values = webhook ? d.values.trim() : "";
  const kept = webhook && was?.source === "webhook" ? was : null;
  return {
    name: d.name,
    source: d.source,
    target: webhook ? null : d.source === "command" ? d.command : d.file,
    every_min: d.source === "command" ? d.every_min : null,
    field: (webhook && d.field.trim()) || null,
    field_values: values ? values.split(",").map((v) => v.trim()) : null,
    effect: d.effect,
    effect_text: d.effect === "prompt" ? d.prompt : d.run,
    with_text: ticked(d),
    proof: webhook ? (kept?.proof ?? "given") : null,
    check: kept?.check ?? null,
  };
}

/** The input that keeps everything of a webhook but its proof. */
export const reproved = (l: ListenerView, proof: string, check: ListenerIn["check"]): ListenerIn => ({
  name: l.name,
  source: l.source,
  target: l.target,
  every_min: l.every_min,
  field: l.field,
  field_values: l.field_values,
  effect: l.effect,
  effect_text: l.effect_text,
  with_text: l.with_text,
  proof,
  check,
});

export const EVERY: { min: number; label: PlainKey }[] = [
  { min: 1, label: "1 min" },
  { min: 5, label: "5 min" },
  { min: 15, label: "15 min" },
  { min: 60, label: "1 hour" },
];

const everyWords = (min: number | null | undefined) => {
  const found = EVERY.find((e) => e.min === min);
  return found ? t(found.label) : "";
};

export function formNote(d: Draft): string {
  const every = everyWords(d.every_min);
  if (d.source === "command" && d.effect === "command") return t("Nier runs the first command every {every}, the second at each signal, as you.", { every });
  if (d.source === "command") return t("Nier runs this command every {every}, as you.", { every });
  if (d.effect === "command") return t("Nier runs this command at each signal, as you.");
  return d.source === "webhook" ? t("Strangers may write part of what a site sends: tick only if you trust it.") : "";
}

export function submitLabel(d: Draft, editing: boolean): string {
  const commands = d.source === "command" || d.effect === "command";
  if (editing) return commands ? t("Allow and save") : t("Save");
  return commands ? t("Allow and add") : t("Add");
}

export interface FieldError {
  field: string;
  why: string;
}

function faultWords(why: string): string {
  let found = /^is over (\d+) characters$/.exec(why);
  if (found) return t("is over {max} characters", { max: found[1] });
  found = /^the name of a header, (\d+) characters at most$/.exec(why);
  if (found) return t("the name of a header, {max} characters at most", { max: found[1] });
  found = /^the signed text, with \{body\}, (\d+) characters at most$/.exec(why);
  return found ? t("the signed text, with {body}, {max} characters at most", { body: "{body}", max: found[1] }) : known(why);
}

/** The server names the field at fault before the reason. */
export function fieldError(message: string): FieldError {
  const found = /^(name|source|target|every_min|field_values|field|effect_text|effect|proof|check\.header|check\.kind|check\.text|check|url|secret): (.+)$/s.exec(message);
  if (!found) return { field: "", why: message };
  const why = faultWords(found[2]);
  return { field: found[1], why: why[0].toUpperCase() + why.slice(1) };
}

export const maskAddress = (address: string) => address.replace(/\/[^/]+$/, "/\u2022\u2022\u2022\u2022\u2022\u2022\u2022\u2022\u2022\u2022\u2022\u2022");

export const SECRET_MASK = "\u2022".repeat(24);

export interface ListenerProposal {
  before?: ListenerIn | null;
  now: ListenerIn;
}

export function listenerProposal(item: Item): ListenerProposal | null {
  if (item.kind !== "proposal" || !item.body) return null;
  const body = JSON.parse(item.body) as { verb?: string; data?: ListenerProposal | null };
  return body.verb === "propose-listener" && body.data ? body.data : null;
}

export interface Said {
  words: string;
  code?: string;
}

const PROVES: Record<string, PlainKey> = { given: "It takes a secret from Nier", pasted: "It gives a secret", address: "The address is the secret" };

function factsOf(l: ListenerIn): Map<PlainKey, Said> {
  const facts = new Map<PlainKey, Said>([["Name", { words: l.name }]]);
  if (l.source === "command") facts.set("Listens to", { words: t("This command, every {every}", { every: everyWords(l.every_min) }), code: l.target ?? "" });
  else if (l.source === "file") facts.set("Listens to", { words: t("This file"), code: l.target ?? "" });
  else {
    const only = l.field ? t(", when {field} is {values}", { field: l.field, values: l.field_values?.join(t(" or ")) ?? "" }) : "";
    facts.set("Listens to", { words: `${t("A webhook")}${only}` });
    const check = l.check;
    const signed = check?.text ? t(", signing {text}", { text: check.text }) : "";
    facts.set("Proof", check ? { words: `${t("Header {header}, {kind}", { header: check.header, kind: check.kind })}${signed}` } : { words: t(PROVES[l.proof ?? "given"]) });
  }
  const does = l.effect === "command" ? t("Runs this command at each signal") : t("Sends the agent this prompt");
  facts.set("Does", { words: does, code: l.effect_text });
  if (l.effect === "prompt" && l.source !== "file") facts.set("The agent reads", { words: l.with_text ? t("What is received") : t("Not what is received") });
  return facts;
}

export interface ProposalFact {
  label: PlainKey;
  before?: Said;
  now?: Said;
}

/** A change says before and after where they differ, once where they do not. */
export function proposalFacts({ before, now }: ListenerProposal): ProposalFact[] {
  const next = factsOf(now);
  // A new listener is named by the question itself.
  if (!before) return [...next].filter(([label]) => label !== "Name").map(([label, said]) => ({ label, now: said }));
  const was = factsOf(before);
  return [...new Set([...was.keys(), ...next.keys()])].flatMap((label): ProposalFact[] => {
    const [a, b] = [was.get(label), next.get(label)];
    if (a?.words === b?.words && a?.code === b?.code) return label === "Name" ? [] : [{ label, now: b }];
    return [{ label, before: a, now: b }];
  });
}
