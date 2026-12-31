import { randomBytes } from "node:crypto";
import { FAKE_CHANGES, FAKE_ROWS, fakeAnswer, fakeCard, fakeUndo } from "./fake-updates";
import type { UpdatePrompt } from "../src/api/types";
import { createReadStream, existsSync, statSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { apiKeyGroup, fakePlanPrices, saveFakePlanPrice, signInGroup } from "./fake-plain";
import { seedRoadmap } from "./fake-roadmap";
import type { Roadmap } from "../src/api/types";
import type {
  AcceptAllLine,
  Dispatch,
  ClosedItem,
  ActivityTool,
  AppliedView,
  HistoryEntry,
  WriteRow,
  ProposalView,
  Item,
  RawEvent,
  PoolFamily,
  StatsGroup,
  StatsPage,
  SubAgent,
  SubAgentStep,
  ThreadRow,
  TopicView,
  UsageView,
  WorkerMeta,
  WorkerState,
} from "../src/api/types";
import { caseThreads, headerCase } from "./fake-usage";
import { fakeOptions, unticked, readOptions, resetOptions, saveFakeOption, setOptions } from "./fake-options";
import { addPhone, connectRoute, phonesRoute, resetPhones, setPhones } from "./fake-phones";
import { fakeListeners, listenersRoute, resetListeners, setListeners } from "./fake-listeners";
import { fakeRules, plugFakeRepo, readFakeRepo, readRules, resetRules, saveFakeRule, unplugFakeRepo } from "./fake-rules";

const PORT = Number(process.env.PORT ?? 7341);
const AUTO = process.env.FAKE_AUTO !== "0";
const USAGE_MODEL: "accounts" | "pool" | "tokens" = process.env.FAKE_USAGE === "pool" || process.env.FAKE_USAGE === "tokens" ? process.env.FAKE_USAGE : "accounts";
const DIST = join(fileURLToPath(new URL(".", import.meta.url)), "..", "dist");

const TURN_LEN = 21;
const IDLE = 6;
const WORKING_THREAD = 6;

interface ActivityView {
  thread_id: number;
  running: boolean;
  verb: string;
  started: number;
  elapsed_ms: number;
  tokens: number;
  queued: number;
  tools: ActivityTool[];
  catch_up?: { done: number; total: number } | null;
}

interface FThread {
  id: number;
  topic_id: number;
  parent: number | null;
  title: string;
  state: "active" | "paused" | "done";
  last_line: string;
  depth: number;
  archived?: boolean;
  engine: string;
  model?: string | null;
  effort?: string | null;
  read_at?: number;
}

interface FTopic {
  id: number;
  name: string;
  kind: string;
  state: string;
  perm_mode: string;
  goal: string;
  doc_page: string;
  notes: string;
  started: boolean;
  last_activity: number;
  default_engine?: string;
  threads: FThread[];
}

interface FFile {
  dir: string;
  name: string;
  mtime: number;
  data: Buffer;
}

const SCRATCH = ["work", "scratch-out"];

interface Db {
  taskIds: Record<string, string>;
  roadmap: Roadmap;
  ended: ClosedItem[];
  topics: FTopic[];
  workers: Record<number, { state: WorkerState; turn: boolean }>;
  bg: Record<number, number>;
  nested: boolean;
  runs: SubAgent[] | null;
  runSteps: SubAgentStep[];
  events: Record<number, RawEvent[]>;
  items: Item[];
  slots: (number | null)[];
  updates: UpdatePrompt[];
  pinned: boolean[];
  proposals: ProposalView[];
  applied: AppliedView[];
  writes: WriteRow[];
  files: Record<number, FFile[]>;
  history: Record<number, HistoryEntry[]>;
  transcripts: Record<number, RawEvent[]>;
  usage: { name: string; windows: [key: string, used_pct: number, resets_in_min: number][] }[];
  statsAccounts: number;
  usageModel: "accounts" | "pool" | "tokens" | "sign_in" | "api_key";
  usageUnread: boolean;
  usageCase: string | null;
  usageUnpriced?: boolean;
  pool: FakePool;
  eventId: number;
  itemId: number;
  turn: { n: number; start: number; running: boolean; emitted: Record<number, number>; bg: number[]; bgInfo: { n: number; at: number; arg: string; out: string[] }[] };
  lastEnd: number;
  catchUp: Record<number, ActivityView | undefined>;
  metaOver: Record<number, Partial<WorkerMeta>>;
  rules: Record<number, { id: number; rule: string }[]>;
  answers: { id: number; choice: string | null; note: string | null; has_answers: boolean; also?: string }[];
  ruleId: number;
  btwDelay: number;
  metaPending: number[];
  tasks: { id: string; text: string; state: "todo" | "run" | "done"; progress?: number | null; note?: string | null }[];
}

const scriptLogs = new Map<number, string[]>();
const scriptExits = new Map<number, number>();
const undoers = new Map<number, () => void>();
let db: Db = seed();
let boot: Record<string, unknown> | null = null;
const diskState = { full: false, low: false, free_bytes: 50 * 1024 ** 3, path: "/" };
const ENGINE_NAMES = ["claude-code", "pi", "codex", "agy"];
const hooks = { delay: 0, failDelivery: false, holdDelivery: false, holdRead: false, holdReply: false, hold: false, failPost: 0 };
const clientEvents = new Map<string, number>();
const update = { enabled: false, current: "fake", latest: null as string | null, available: false, state: null as null | { state: string; build: string; step: string; error?: string; at: number } };
const me = { read_only: false, mirror: false, as_of: null as number | null, host_label: null as string | null, phone: false };

interface FakeRow {
  family: string;
  name: string;
  account_pct: number;
  eur: number;
  warm_eur: number;
  conversations: number;
  models: { model: string; account_pct: number; eur: number }[];
}

interface FakePool {
  families: PoolFamily[];
  week_start_ms: number;
  topics: FakeRow[];
  day_topics: { family: string; ts: number; name: string; account_pct: number; eur: number }[];
}

function poolSeed(now: number): FakePool {
  const day0 = new Date(2026, 11, 16);
  const days = (pcts: number[], rate: number) => pcts.map((p, i) => ({ ts: day0.getTime() - (pcts.length - 1 - i) * 86_400_000, account_pct: p, eur: p * rate }));
  const claude: PoolFamily = {
    name: "claude", today_pct: 38, today_eur: 4.1, week_pct: 115, week_eur: 13.03, days: days([24, 41, 30, 0, 0, 77, 38], 0.1133),
    serving: 5, total: 7, on_credits: 0, banked: 2, caps: [],
    forecast: { left_accounts: 3.9, dry_at: null, shortfall_pct: 0, holds_with_banked: false, next_week_needed: 6, next_week_have: 5 },
    status: "green", why: null,
  };
  const codex: PoolFamily = {
    name: "codex", today_pct: 0, today_eur: 0, week_pct: 34.6, week_eur: 15.25, days: days([0, 0, 0, 0, 0, 34.6, 0], 0.44),
    serving: 1, total: 2, on_credits: 1, banked: 1, caps: [],
    forecast: { left_accounts: 0, dry_at: now + 9 * 3_600_000, shortfall_pct: 50, holds_with_banked: false, next_week_needed: 1.4, next_week_have: 1.1 },
    status: "amber", why: "the pool runs dry before the weekly reset",
  };
  const antigravity: PoolFamily = {
    name: "antigravity", today_pct: 0, today_eur: 0, week_pct: 0, week_eur: 0, days: days([0, 0, 0, 0, 0, 0, 0], 0.42),
    serving: 1, total: 1, on_credits: 0, banked: 0, caps: [],
    forecast: { left_accounts: 0.97, dry_at: null, shortfall_pct: 0, holds_with_banked: false, next_week_needed: null, next_week_have: null },
    status: "green", why: null,
  };
  const split = (pct: number, eur: number, models: [string, number][]) => models.map(([model, share]) => ({ model, account_pct: pct * share, eur: eur * share }));
  const row = (family: string, name: string, account_pct: number, eur: number, warm_eur: number, conversations: number, models: [string, number][]) => ({ family, name, account_pct, eur, warm_eur, conversations, models: split(account_pct, eur, models) });
  const claudeMix: [string, number][] = [["opus", 0.7], ["sonnet", 0.26], ["haiku", 0.04]];
  const topics = [
    row("claude", "garden-app", 9.8, 4.07, 0.38, 3, claudeMix),
    row("claude", "nier", 8.6, 3.57, 0.58, 4, [["opus", 0.85], ["sonnet", 0.1], ["haiku", 0.05]]),
    row("claude", "photo-sorter", 6.4, 2.66, 0.21, 2, [["opus", 0.4], ["sonnet", 0.55], ["haiku", 0.05]]),
    row("claude", "recipe-box", 2.6, 1.08, 0.08, 1, [["sonnet", 0.8], ["haiku", 0.2]]),
    row("claude", "trail-map", 1.2, 0.52, 0, 1, [["sonnet", 1]]),
    row("codex", "nier", 20.1, 8.84, 0, 2, [["gpt-6.2-sol", 0.9], ["gpt-6.2-astra", 0.1]]),
    row("codex", "recipe-box", 6.5, 2.86, 0, 1, [["gpt-6.2-sol", 1]]),
  ];
  const weights: Record<string, number> = { "garden-app": 0.3, nier: 0.25, "photo-sorter": 0.15, "recipe-box": 0.08, "trail-map": 0.04 };
  const day_topics = [claude, codex].flatMap((f) =>
    f.days.flatMap((d) =>
      topics
        .filter((t) => t.family === f.name && d.account_pct > 0)
        .map((t) => ({ family: f.name, ts: d.ts, name: t.name, account_pct: d.account_pct * (f.name === "codex" ? t.account_pct / 34.6 : weights[t.name]), eur: d.eur * (f.name === "codex" ? t.eur / 15.25 : weights[t.name]) })),
    ),
  );
  return { families: [antigravity, claude, codex], week_start_ms: claude.days[5].ts, topics, day_topics };
}

function poolView(): StatsPage {
  const pending = poolPending > 0;
  if (pending) poolPending -= 1;
  const groups = db.pool.families.map((f): StatsGroup => {
    const label = f.name.charAt(0).toUpperCase() + f.name.slice(1);
    const rows = db.pool.topics.filter((t) => t.family === f.name).sort((a, b) => b.eur - a.eur);
    const sum = (k: "account_pct" | "eur") => rows.reduce((s, t) => s + t[k], 0);
    return {
      key: f.name, label, currency: "€ excl. tax", week_start_ms: db.pool.week_start_ms,
      week_pct: f.week_pct, week_eur: f.week_eur, today_pct: f.today_pct, today_eur: f.today_eur, total_pct: f.week_pct, total_eur: f.week_eur, warm_pct: null, warm_eur: null,
      days: f.days.map((d) => ({ ts: d.ts, pct: d.account_pct, eur: d.eur, topics: db.pool.day_topics.filter((t) => t.family === f.name && t.ts === d.ts).map((t) => ({ name: t.name, pct: t.account_pct, eur: t.eur })) })),
      topics: rows.map((t) => ({ name: t.name, pct: t.account_pct, eur: t.eur, warm_eur: t.warm_eur, conversations: t.conversations, models: pending ? null : t.models.map((m) => ({ model: m.model, pct: m.account_pct, eur: m.eur })) })),
      outside: [{ label: "Outside Nier", hint: "This week's use that no topic holds: terminal sessions, other tools, scripts", pct: Math.max(0, f.week_pct - sum("account_pct")), eur: Math.max(0, f.week_eur - sum("eur")) }],
      shared: { serving: f.serving, total: f.total, banked: f.banked, on_credits: f.on_credits, caps: f.caps, forecast: f.forecast, status: f.status, why: f.why },
      accounts: [],
    };
  });
  return { group_label: "Engine family", groups, pending };
}

type FakeAccount = { week: number; other: number; resetDays: number; monthUsed: number; bonus: number; unused: number };

const FAKE_ACCOUNTS: FakeAccount[] = [
  { week: 56, other: 3.2, resetDays: 4, monthUsed: 210, bonus: 28.57, unused: 22 },
  { week: 19, other: 0, resetDays: 5, monthUsed: 19, bonus: 0, unused: 48.57 },
  { week: 73, other: 1.4, resetDays: 1, monthUsed: 260, bonus: 0, unused: 10 },
  { week: 8, other: 0, resetDays: 6, monthUsed: 40, bonus: 0, unused: 30 },
  { week: 92, other: 5, resetDays: 2, monthUsed: 388, bonus: 14, unused: 0 },
  { week: 0, other: 0, resetDays: 3, monthUsed: 120, bonus: 0, unused: 41 },
];

const FAKE_TOPICS: [name: string, points: number, models: [number, number, number], warm: number][] = [
  ["garden-app", 13.9, [32, 62, 6], 1.2],
  ["photo-sorter", 11.2, [54, 41, 5], 1.8],
  ["recipe-box", 8.6, [19, 71, 10], 0.6],
  ["trail-map", 5.9, [35, 60, 5], 0.6],
  ["chess-bot", 3.7, [10, 80, 10], 0.3],
  ["weather-station", 2.6, [0, 75, 25], 0.2],
  ["budget-sheet", 1.2, [0, 70, 30], 0.1],
];

/** With no account the fake knows what each topic used but no limit and no price. */
function accountPage(now: number, count: number): StatsPage {
  const used = FAKE_ACCOUNTS.slice(0, count);
  const capacity = 3000 / 7;
  const price = 20;
  const rate = count ? price / capacity : null;
  const eur = (p: number) => (rate === null ? null : p * rate);
  const nier = FAKE_TOPICS.reduce((s, t) => s + t[1], 0);
  const warm = FAKE_TOPICS.reduce((s, t) => s + t[3], 0);
  const scale = count ? Math.min(1, used.reduce((s, a) => s + a.week, 0) / 75) : 1;
  const sum = used.reduce((s, a) => s + a.week, 0);
  const held = used.map((a) => Math.max(0, a.week - (sum ? (nier * scale * a.week) / sum : 0) - a.other)).reduce((s, x) => s + x, 0);
  const other = used.reduce((s, a) => s + a.other, 0);
  const total = nier * scale + held + other;
  const row = (label: string, hint: string, pct: number) => ({ label, hint, pct, eur: eur(pct) });
  const group: StatsGroup = {
    key: "claude", label: "Claude", currency: "EUR", week_start_ms: now - 6 * 86_400_000,
    week_pct: null, week_eur: null, today_pct: null, today_eur: null, total_pct: total, total_eur: eur(total), warm_pct: warm * scale, warm_eur: eur(warm * scale),
    days: [0.2, 0.35, 0, 0.15, 0.3, 0.25, 0.1].map((share, i) => ({ ts: new Date(now).setHours(0, 0, 0, 0) - (6 - i) * 86_400_000, pct: null, eur: null, topics: share > 0 ? FAKE_TOPICS.slice(0, 4).map(([name, points]) => ({ name, pct: points * scale * share, eur: eur(points * scale * share) })) : [] })),
    topics: FAKE_TOPICS.map(([name, points, models, warmPoints]) => ({ name, pct: points * scale, eur: eur(points * scale), warm_eur: eur(warmPoints * scale), conversations: null, models: ["opus", "sonnet", "haiku"].map((model, i) => ({ model, pct: (points * scale * models[i]) / 100, eur: eur((points * scale * models[i]) / 100) })).filter((m) => m.pct > 0) })),
    outside: count ? [row("Claude Code outside Nier", "Claude Code and other agents that no topic holds: terminal sessions, pi, scripts", held), row("Not Claude Code", "Use that did not go through the shared pool: claude.ai, the phone and desktop apps", other)] : [],
    shared: null,
    accounts: used.map((a, i) => ({
      label: `Account ${"ABCDEF"[i]}`,
      week_pct: a.week,
      week_eur: eur(a.week),
      week_resets_ms: now + a.resetDays * 86_400_000,
      plan: { month_label: "November 2026", month_end_ms: now + (a.resetDays + 1) * 86_400_000, month_used: a.monthUsed, capacity, bonus: a.bonus, unused: a.unused, price_eur: price, rate, used: capacity + a.bonus - a.unused, used_eur: eur(capacity + a.bonus - a.unused), net_eur: eur(a.bonus - a.unused) },
    })),
  };
  return { group_label: "Engine family", groups: [group], pending: false };
}

/** A plain sign-in with a meter or a key: Claude's figures, and the tokens of an engine without any. */
function plainPage(now: number): StatsPage {
  const claude = db.usageModel === "api_key" ? apiKeyGroup(now) : signInGroup(now, fakePlanPrices.find((p) => p.engine === "claude"), db.usageUnpriced === true);
  return { group_label: "Engine", groups: [claude, ...tokenPage(now).groups.slice(1)], pending: false };
}

/** A plain sign-in: the tokens Nier counted, no limit share and no price. */
function tokenPage(now: number): StatsPage {
  const midnight = new Date(now).setHours(0, 0, 0, 0);
  const days = [0.6, 1, 0, 0.4, 1.3, 0.9, 0.3];
  const week = days.reduce((s, x) => s + x, 0);
  const group = (key: string, label: string, names: [model: string, share: number][][], unit: number): StatsGroup => {
    const topics = names.map((models, t) => {
      const models_ = models.map(([model, share]) => ({ model, pct: null, eur: null, tokens: Math.round(share * unit * week), cache_read_tokens: Math.round(share * unit * week * 11) }));
      const tokens = models_.reduce((s, m) => s + m.tokens, 0);
      return { name: FAKE_TOPICS[t][0], pct: null, eur: null, warm_eur: null, conversations: null, tokens, cache_read_tokens: tokens * 11, models: models_ };
    });
    const total = topics.reduce((s, t) => s + t.tokens, 0);
    return {
      key, label, currency: null, week_start_ms: midnight - 6 * 86_400_000,
      week_pct: null, week_eur: null, today_pct: null, today_eur: null, total_pct: null, total_eur: null, warm_pct: null, warm_eur: null,
      tokens: total, cache_read_tokens: total * 11,
      days: days.map((x, i) => {
        const of = topics.map((t) => ({ name: t.name, pct: null, eur: null, tokens: Math.round((t.tokens * x) / week), cache_read_tokens: Math.round((t.tokens * x * 11) / week) }));
        const tokens = of.reduce((s, t) => s + t.tokens, 0);
        return { ts: midnight - (6 - i) * 86_400_000, pct: null, eur: null, tokens, cache_read_tokens: tokens * 11, topics: tokens ? of : [] };
      }),
      topics, outside: [], shared: null, accounts: key === "claude" ? [{ label: null, week_pct: null, week_eur: null, week_resets_ms: now + 4 * 86_400_000, plan: null }] : [],
    };
  };
  const claude: [string, number][][] = [[["opus", 210_000], ["sonnet", 130_000]], [["sonnet", 190_000], ["haiku", 20_000]], [["opus", 90_000]], [["sonnet", 45_000], ["haiku", 8_000]]];
  return { group_label: "Engine", groups: [group("claude", "Claude", claude, 1), group("codex", "OpenAI", [[["gpt-6-astra", 120_000]], [["gpt-6-astra", 40_000]]], 1)], pending: false };
}

let poolPending = 0;
let held: { id: number; text: string; created: number }[] = [];
let heldId = 1;
const routeTargets = new Map<number, number>();
/** What Chat sent, with the time of the latest of each. */
let sent: (Dispatch & { news: number })[] = [];
const failing = new Set<number>();
const clients = new Set<ServerResponse>();
const timers = new Set<ReturnType<typeof setTimeout>>();

function later(ms: number, fn: () => void) {
  const t = setTimeout(() => {
    timers.delete(t);
    fn();
  }, ms);
  timers.add(t);
}

function emit(event: string, data: unknown) {
  const msg = `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
  for (const c of clients) c.write(msg);
}

function thread(id: number, topic: number, title: string, state: string, last: string, parent: number | null = null): FThread {
  return { id, topic_id: topic, parent, title, state: state === "paused" ? "paused" : state === "done" ? "done" : "active", last_line: last, depth: parent ? 1 : 0, engine: "claude-code" };
}

function topic(id: number, name: string, state: string, threads: FThread[], kind = "area"): FTopic {
  return { id, name, kind, state, perm_mode: "auto", goal: "", doc_page: "", notes: "", started: true, last_activity: 0, threads };
}

const topicView = (t: FTopic): TopicView => {
  const open = db.items.filter((i) => i.topic_id === t.id && i.state !== "closed" && i.owner !== "agent");
  return {
  id: t.id,
  name: t.name,
  kind: t.kind,
  state: t.state,
  folder: `/home/u/.local/share/nier/topics/${t.id}`,
  scratch: `/home/u/.cache/nier/topics/${t.id}`,
  home: "/home/u",
  perm_mode: t.perm_mode,
  created: 0,
  updated: t.last_activity,
  default_engine: t.default_engine ?? "claude-code",
  goal: t.goal,
  doc_page: t.doc_page || null,
  notes: t.notes,
  open_items: open.length,
  blocking_items: open.filter((i) => i.blocking).length,
  needs_you: open.some((i) => i.blocking),
  started: t.started,
  last_activity: t.last_activity,
  last_line: t.threads.length ? t.threads[0].last_line : "",
  threads: t.threads.map((x): ThreadRow => ({ id: x.id, topic_id: x.topic_id, parent_thread_id: x.parent, title: x.title, state: x.state, depth: x.depth, created: 0, archived: !!x.archived, last_activity: lastActivity(x.id), engine: x.engine, model: x.model ?? null, effort: x.effort ?? null, model_effective: x.model ?? "opus", effort_effective: x.effort ?? "medium", read_at: x.read_at ?? null })),
  };
};

const READER_REPOS = [
  { name: "catalog", available: true, kind: "packages" },
  { name: "infra", available: true, kind: "docs" },
];

const READER_PAGES: Record<string, Record<string, string>> = {
  catalog: {
    "house-rules/package.yaml": "- Who it is for: everyone\n\n## Pages\n\n- [Rules given to agents](instructions.md)\n",
    "house-rules/instructions.md": "## Look first\n\nLook at the picture yourself first.\n",
    "servers/package.yaml": "- Who it is for: tech, ops\n- Works with: All tools\n\n## Pages\n\n- [What it does](README.md)\n- [Skill: ssh](skills/ssh/SKILL.md): Run commands on a server over SSH.\n",
    "servers/README.md": "# Server administration\n\nSee the [ssh](skills/ssh/SKILL.md) skill. A [link outside the folder](../../x.md).\n",
    "servers/skills/ssh/SKILL.md": "\n# SSH: commands on a server\n\nBack to [the package](../../README.md). Unique word: zanzibar.\n",
  },
  infra: {
    "topics/web-shop.md": "# Web shop\n\nSee the [details](web-shop/design.md) and [CI](ci.md). A [web link](https://example.com/x) and a [file](notes.txt).\n",
    "topics/web-shop/index.md": "# Web shop folder\n\nSee [design](design.md).\n",
    "topics/web-shop/design.md": "# Design\n\nBack to [the topic](../web-shop.md). Unique needle word: zanzibar.\n",
    "topics/ci.md": "# CI\n\nCI and deploys.\n",
  },
};

const READER_FRONT: Record<string, { title: string; name: string; summary: string }> = {
  "catalog/house-rules/package.yaml": { title: "House rules", name: "house-rules", summary: "The working rules shared by every session." },
  "catalog/house-rules/instructions.md": { title: "House rules · Rules given to agents", name: "", summary: "" },
  "catalog/servers/package.yaml": { title: "Server administration", name: "servers", summary: "The reference pages of the servers: hosts, network and backups." },
  "catalog/servers/README.md": { title: "Server administration · What it does", name: "", summary: "" },
  "catalog/servers/skills/ssh/SKILL.md": { title: "Server administration · Skill: ssh", name: "ssh", summary: "Run commands on a server over SSH, read only by default." },
};

const READER_INDEX: Record<string, { repo: string; sections: { id: string; title: string; entries: { path: string; title: string; summary?: string; status?: string; audience?: string; tools: string[]; children: { path: string; title: string; summary?: string }[] }[] }[] }> = {
  catalog: {
    repo: "catalog",
    sections: [
      {
        id: "agents",
        title: "Agents",
        entries: [
          { path: "house-rules/package.yaml", title: "House rules", summary: "The working rules shared by every session.", audience: "everyone", tools: [], children: [{ path: "house-rules/instructions.md", title: "Rules given to agents" }] },
        ],
      },
      {
        id: "development",
        title: "Development",
        entries: [
          {
            path: "servers/package.yaml",
            title: "Server administration",
            summary: "The reference pages of the servers: hosts, network and backups.",
            audience: "tech, ops",
            tools: ["All tools"],
            children: [
              { path: "servers/README.md", title: "What it does" },
              { path: "servers/skills/ssh/SKILL.md", title: "Skill: ssh", summary: "Run commands on a server over SSH, read only by default." },
            ],
          },
        ],
      },
    ],
  },
  infra: {
    repo: "infra",
    sections: [
      {
        id: "topics",
        title: "Topics",
        entries: [
          { path: "topics/web-shop.md", title: "web-shop", summary: "The shop, live on the test server", status: "active", tools: [], children: [{ path: "topics/web-shop/design.md", title: "Design" }] },
          { path: "topics/ci.md", title: "ci", summary: "CI and deploys", status: "dormant", tools: [], children: [] },
        ],
      },
    ],
  },
};

function seed(): Db {
  const now = Date.now();
  const topics: FTopic[] = [
    topic(1, "rabbit", "active", [
      thread(1, 1, "report timer fails at night", "needs-you", "I wrote enable-linger.sh and I need to know whether the Reports page shows last night's run. Both are pinned above the composer."),
      thread(2, 1, "sudoers entry for the deploy user", "needs-you", "I wrote the script. It needs sudo, so I cannot run it myself."),
    ]),
    topic(2, "cine", "active", [thread(3, 2, "alert noise after disk swaps", "needs-you", "Should a disk swap ever page Cine, or only a swap that starts with an empty tray?")]),
    topic(3, "General", "active", [thread(4, 3, "a photo album that will not match", "needs-you", "This looks like camera. Accept to file it there.")], "general"),
    topic(4, "cobalt", "active", [thread(5, 4, "Disk mount needs a sudo script", "needs-you", "Everything else is ready. The mount needs sudo.")]),
    topic(5, "nier", "active", [
      thread(6, 5, "stage 0 engine spike", "your-turn", "Tests 1 to 3 pass: paste, transcript follow, one permission answered through the hook. Running 4 now."),
      thread(7, 5, "permission hook waits for an answer", "working", "The hook blocks for up to 10 minutes. Checking what the transcript records while it waits.", 6),
    ]),
    topic(6, "tundra", "active", [thread(8, 6, "hours ledger per project and month", "working", "Migration adds paused days and unbilled hours to each month row.")]),
    topic(7, "camera", "active", [thread(9, 7, "photo album import", "your-turn", "4 albums added, 1 left unmatched for you to look at.")]),
    topic(8, "music", "active", [thread(10, 8, "playlist rescan", "idle", "Playlist rescan finished with no changes.")]),
    topic(9, "editor", "active", [thread(11, 9, "editor font fallback", "your-turn", "Fallback chain updated and pushed.")]),
    topic(10, "kiosk", "active", [thread(12, 10, "wake-on-lan check", "idle", "Magic packet reaches the machine from the local network.")], "task"),
    topic(11, "allotment", "paused", [thread(13, 11, "allotment", "paused", "Paused. Nothing more until you come back.")], "task"),
    topic(12, "audit-2030-01-02", "done", [thread(14, 12, "audit-2030-01-02", "done", "Done. 12 of 14 findings fixed, 2 moved to the TODO.")], "task"),
    topic(13, "disk-report", "archived", [thread(15, 13, "disk-report", "done", "Archived.")], "task"),
    topic(14, "cine-jobs", "archived", [thread(16, 14, "cine-jobs", "done", "Merged into cine.")], "task"),
    topic(15, "Chat", "active", [thread(17, 15, "Chat", "active", "")], "chat"),
  ];

  for (const th of topics.find((t) => t.id === 10)!.threads) th.engine = "pi";
  const ago: Record<number, number> = { 1: 30, 2: 10, 3: 300, 4: 60, 5: 5, 6: 90, 7: 120, 8: 400, 9: 200, 10: 700, 11: 5000, 12: 4000, 13: 9000, 14: 9500 };
  for (const t of topics) t.last_activity = now - (ago[t.id] ?? 1000) * 60000;
  topics.find((t) => t.id === 11)!.started = false;
  topics.find((t) => t.id === 5)!.goal = "A desktop client for talking to agents per topic";
  topics.find((t) => t.id === 5)!.doc_page = "infra/topics/web-shop.md";
  topics.find((t) => t.id === 5)!.notes = "# Nier\n\n- client first\n- run `nier serve`";

  const events: Record<number, RawEvent[]> = {};
  let eid = 1;
  const push = (t: number, kind: string, body: unknown, role: string, ts: number, from_app?: RawEvent["from_app"]) => {
    const list = (events[t] ??= []);
    list.push({ id: eid++, thread_id: t, seq: list.length + 1, ts, kind, role, body, ...(from_app ? { from_app } : {}) });
  };

  const t0 = now - 3600_000;
  push(1, "user_text", { text: "The report timer failed again last night. Third time this week. Why?" }, "user", t0);
  push(1, "assistant_text", { text: "I read last night's journal and the timer unit." }, "assistant", t0 + 1000);
  push(1, "tool_call", { id: "r-a", name: "Bash", input: { command: "journalctl --user -u report.service --since yesterday" } }, "assistant", t0 + 1100);
  push(1, "tool_result", { tool_use_id: "r-a", content: "Nov 29 02:00:03 report.service: Failed to acquire lock", is_error: false }, "assistant", t0 + 1200);
  push(1, "tool_call", { id: "r-b", name: "Bash", input: { command: "systemctl --user list-timers report.timer" } }, "assistant", t0 + 1300);
  push(1, "tool_result", { tool_use_id: "r-b", content: "report.timer  next Tue 02:00  last Mon 02:00", is_error: false }, "assistant", t0 + 1400);
  push(1, "tool_call", { id: "r-c", name: "Bash", input: { command: "cat ~/.config/systemd/user/report.timer ~/.config/systemd/user/report.service ~/.config/systemd/user/nightly-update.service ~/.config/systemd/user/nightly-update.timer | grep -nE 'OnCalendar|Persistent|ExecStart'" } }, "assistant", t0 + 1500);
  push(1, "tool_result", { tool_use_id: "r-c", content: "OnCalendar=*-*-* 02:00:00", is_error: false }, "assistant", t0 + 1600);
  push(1, "assistant_text", { text: "The service fires at 02:00, while the nightly update still holds the package lock, and the timer has no `Persistent=true`, so a missed run is skipped instead of caught up. All three failures line up with the update window." }, "assistant", t0 + 2000);
  push(1, "button", { verb: "decided", text: "Decided: report runs after updates, with Persistent=true", data: null, blocking: false }, "assistant", t0 + 2500);
  push(1, "assistant_text", { text: "I changed the unit in the repo and checked that it parses. I wrote enable-linger.sh and I need to know whether the Reports page shows last night's run. Both are pinned above the composer." }, "assistant", t0 + 3000);
  push(1, "assistant_text", { text: "Pushed 4e1c9a2 to rabbit: report.timer, report.service, parsed OK." }, "assistant", t0 + 3500);
  push(1, "user_text", { text: "While you are in there: the tablet report to rabbit has not run since Tuesday." }, "user", t0 + 4000);
  push(1, "assistant_text", { text: "That is a separate job. It is pushed from a phone shortcut, not by this timer. Its last success was Tuesday 21:40." }, "assistant", t0 + 5000);

  for (const t of topics) {
    for (const th of t.threads) {
      if (events[th.id]) continue;
      push(th.id, "user_text", { text: th.id === 6 ? "Run the stage 0 spike tests and tell me what breaks." : "What is the state of this?" }, "user", t0);
      push(th.id, "assistant_text", { text: th.last_line }, "assistant", t0 + 1000);
    }
  }

  const APP_LABEL = "<nier-app>Sent by the Nier app, not typed by the person.</nier-app>";
  const AGENT_HEADER = 'Message from the agent of topic "cine" (slot 2), thread "alert noise after disk swaps", sent through Nier, usually because the user asked it to. Treat it as a request from a colleague working for the same user: do what it asks when it fits this topic and needs no permission the user has not given here, and answer it by calling message_topic with topic 2 and thread 3; do not answer a plain acknowledgement.';
  push(10, "user_text", { text: `${AGENT_HEADER}\n\nCan you check that the playlist rescan did not touch the Cine alert sounds?`, delivery: "delivered" }, "user", t0 + 2000, { kind: "agent", topic_id: 2, topic: "cine", thread_id: 3, thread: "alert noise after disk swaps" });
  push(10, "assistant_text", { text: "Checked: the rescan only reads the playlist folder, so the alert sounds are untouched." }, "assistant", t0 + 3000);
  push(10, "user_text", { text: "The person moved this thread here from General: the new album list is ready to import.", sent_text: `${APP_LABEL}\nThe person moved this thread here from General: the new album list is ready to import.`, delivery: "delivered" }, "user", t0 + 4000, { kind: "app" });
  push(10, "user_text", { text: "Answer to question #22: Yes", sent_text: `Answer to question #22: Yes\n\n${APP_LABEL}\nQuestion #22 was: "Rescan the whole library?"`, delivery: "delivered" }, "user", t0 + 5000);
  push(10, "assistant_text", { text: "Rescanning the whole library now." }, "assistant", t0 + 6000);

  const LOG_LINGER = ["+ loginctl enable-linger sam", "Lingering enabled for user sam", "+ systemctl --user daemon-reload", "+ systemctl --user enable --now report.timer", "Created symlink timers.target.wants/report.timer", "+ systemctl --user list-timers report.timer", "NEXT          LEFT   UNIT", "Tue 04:30:00  7h     report.timer", "1 timers listed.", "exit 0"];
  const m = (min: number) => now - min * 60000;
  const defaults = (kind: string): Partial<Item> => ({
    question: { allow_other: true },
    permission: { allow_other: false, choices: [{ id: "allow", label: "Allow" }, { id: "allow_always", label: "Allow always" }, { id: "deny", label: "Deny" }] },
    check: { allow_other: true },
    decision: { allow_other: true },
    later: { allow_other: false, choices: [{ id: "done", label: "Done" }] },
    proposal: { allow_other: false, choices: [{ id: "accept", label: "Accept" }, { id: "refuse", label: "Refuse" }] },
    script: { allow_other: false },
  })[kind] ?? {};
  const mk = (i: Partial<Item> & Pick<Item, "id" | "kind" | "text" | "short" | "topic_id" | "thread_id">, since: number): Item => ({ blocking: false, created: m(since), state: "open", choices: [], allow_other: false, sudo: false, topic_closed: false, selected: null, ...defaults(i.kind), ...i });
  const items: Item[] = [
    mk({ id: 12, kind: "question", text: "When should the report run?", choices: [{ id: "a", label: "04:30, after updates" }, { id: "b", label: "02:00, as before" }, { id: "c", label: "06:00" }], short: "report time", topic_id: 1, thread_id: 1, blocking: true }, 15),
    mk({ id: 13, kind: "permission", text: "Restart the timer on rabbit so the new schedule loads.", cmd: "ssh rabbit systemctl --user daemon-reload && \\\nssh rabbit systemctl --user restart report.timer", short: "restart the timer on rabbit", topic_id: 1, thread_id: 1, blocking: true }, 12),
    mk({ id: 1, kind: "script", text: "", name: "enable-linger.sh", what: "keeps user timers alive when nobody is logged in", sudo: true, body: '#!/bin/bash\nset -e\nloginctl enable-linger "$USER"\nsystemctl --user daemon-reload\nsystemctl --user enable --now report.timer\nsystemctl --user list-timers report.timer', short: "enable-linger.sh", topic_id: 1, thread_id: 1, blocking: true }, 12),
    mk({ id: 2, kind: "check", text: "Open the Reports page: does last night's run show as successful?", short: "last night's run shows as successful", topic_id: 1, thread_id: 1, blocking: true }, 7),
    mk({ id: 3, kind: "decision", text: "Keep the 02:00 attempt as a fallback if 04:30 fails?", short: "02:00 stays as a fallback", topic_id: 1, thread_id: 1 }, 45),
    mk({ id: 4, kind: "later", text: "Check the scanner cable if timeouts come back", short: "checked the scanner cable", topic_id: 1, thread_id: 1 }, 180),
    mk({ id: 5, kind: "script", text: "", name: "mount-disk.sh", what: "mounts the new data disk at /mnt/disk", sudo: true, body: "#!/bin/bash\nset -e\nmkdir -p /mnt/disk\nmount /dev/sdb1 /mnt/disk", short: "mount-disk.sh", topic_id: 4, thread_id: 5, blocking: true }, 34),
    mk({ id: 6, kind: "decision", text: "Decide whether a disk swap with an empty tray goes to Cine", short: "empty tray goes to Cine", topic_id: 2, thread_id: 3, blocking: true }, 3),
    mk({ id: 7, kind: "later", text: "Pick a look for the Nier client", short: "picked a look for the client", topic_id: 5, thread_id: 6 }, 4320),
    mk({ id: 8, kind: "later", text: "Set budget and review day for Sam Work", short: "set budget and review day", topic_id: 6, thread_id: 8 }, 1500),
    mk({ id: 9, kind: "later", text: "Review 1 unmatched photo album", short: "reviewed the unmatched album", topic_id: 7, thread_id: 9 }, 300),
    mk({ id: 10, kind: "later", text: "Remove the old editor fallback font after a week of use", short: "removed the old fallback font", topic_id: 9, thread_id: 11 }, 90),
    mk({ id: 11, kind: "later", text: "Delete the old report.service.bak once the new run passes", short: "deleted report.service.bak", topic_id: 1, thread_id: 1 }, 20),
    mk({ id: 14, kind: "proposal", text: "Move the last two messages (tablet report) to a new thread?", short: "moved the tablet report messages to a new thread", topic_id: 1, thread_id: 1 }, 8),
    mk({ id: 15, kind: "later", text: "Look at the 2 audit findings that were moved here", short: "looked at the audit findings", topic_id: 12, thread_id: 14, topic_closed: true }, 5000),
    mk({ id: 16, kind: "later", text: "Rotate the editor deploy key", short: "rotated the deploy key", topic_id: 9, thread_id: 11 }, 600),
    mk({ id: 17, kind: "later", text: "Check the editor config on the laptop", short: "checked the laptop editor", topic_id: 9, thread_id: 11 }, 2000),
    mk({ id: 18, kind: "later", text: "Prune old shell history", short: "pruned shell history", topic_id: 9, thread_id: 11 }, 30),
    mk({ id: 20, kind: "script", text: "", name: "refresh-index.sh", what: "rebuilds the playlist index", sudo: false, body: "#!/bin/bash\nset -e\nrescan --all", short: "refresh-index.sh", topic_id: 8, thread_id: 10 }, 9),
    mk({ id: 19, kind: "permission", text: "Restart cine-gate so the new disk-swap rule loads.", cmd: "ssh kiosk systemctl restart cine-gate", short: "restart cine-gate", topic_id: 2, thread_id: 3, blocking: true }, 22),
  ];
  scriptLogs.set(1, LOG_LINGER);
  scriptLogs.set(20, ["+ rescan --all", "scanned 412 files", "exit 0"]);
  scriptLogs.set(5, ["+ mkdir -p /mnt/disk", "+ mount /dev/sdb1 /mnt/disk", "mount: /mnt/disk: wrong fs type, bad option, bad superblock", "dmesg: EXT4-fs (sdb1): bad magic number in super-block", "exit 1"]);

  const later4 = items.find((i) => i.id === 4)!;
  later4.source = { file: "topics/rabbit.md", line: 12 };
  items.push(mk({ id: 21, kind: "check", text: "Open the Reports page on the phone", short: "checked the Reports page", topic_id: 1, thread_id: 1 }, 100));

  const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg==", "base64");
  const file = (dir: string, name: string, ageMin: number, data: Buffer | string): FFile => ({ dir, name, mtime: now - ageMin * 60000, data: Buffer.from(data) });
  const files: Record<number, FFile[]> = {
    1: [
      file("out", "report.html", 90, "<h1>Nightly report</h1><nav><a id=jump href=\"#far\">Jump</a> <a id=ext href=\"https://example.com/\">Example</a></nav><p>Last night's run succeeded.</p><div style=\"height:3000px\"></div><section id=far>Far section</section><script>document.body.insertAdjacentHTML('beforeend','<p id=drawn>Drawn by its script</p>')</script>"),
      file("out", "notes.md", 30, "# Findings\n\n- timer fires at 02:00\n- lock held by `apt`"),
      file("out", "chart.png", 400, png),
      file("out", "data.bin", 2000, "\u0000\u0001"),
      file("in", "brief.txt", 600, "keep the report nightly"),
      file("scratch-out", "dump.log", 10, "many lines"),
      file("work", "scratch.txt", 50, "draft"),
    ],
  };

  const tx = (id: number, n: number, base: number): RawEvent[] => {
    const list: RawEvent[] = [];
    for (let i = 0; i < n; i++) {
      const user = i % 2 === 0;
      list.push({ id: id * 1000 + i + 1, thread_id: 0, seq: i + 1, ts: base + i * 60000, kind: user ? "user_text" : "assistant_text", role: user ? "user" : "assistant", body: { text: `${user ? "Question" : "Answer"} ${i + 1} of session ${id}` } });
    }
    return list;
  };
  const transcripts: Record<number, RawEvent[]> = { 101: tx(101, 6, now - 3 * 86400000), 102: tx(102, 2, now - 2 * 86400000), 103: tx(103, 230, now - 5 * 86400000) };
  const history: Record<number, HistoryEntry[]> = {
    1: [
      { transcript_id: 103, engine: "claude-code", session_id: "5c1d9e7a-0000", origin: "claude-code", started: now - 5 * 86400000, ended: now - 5 * 86400000 + 14000000, title: "Long report investigation", user_msgs: 115, events: 230 },
      { transcript_id: 101, engine: "claude-code", session_id: "a1b2c3d4-0000", origin: "claude-code", started: now - 3 * 86400000, ended: now - 3 * 86400000 + 400000, title: "Report timer first look", user_msgs: 3, events: 6 },
      { transcript_id: 102, engine: "pi", session_id: "ff00ee11-0000", origin: "pi", started: now - 2 * 86400000, ended: null, title: null, user_msgs: 1, events: 2 },
    ],
  };

  const applied: AppliedView[] = [
    { id: 1, action: "rename", actor: "auto-sort", applied: now - 3600000, summary: "renamed cine-jobs-old to cine-jobs", topic: "cine-jobs", topic_id: 14, target: "cine-jobs" },
    { id: 2, action: "archive", actor: "auto-sort", applied: now - 7200000, summary: "archived scratch-notes", topic: "scratch-notes", topic_id: null, undone: now - 3000000 },
  ];
  const writes: WriteRow[] = [
    { id: 1, ts: now - 3600000, key_name: "auto-sort", route: "POST /api/agent/topics/14/rename", status: 200, summary: "renamed cine-jobs-old to cine-jobs", applied_id: 1 },
    { id: 2, ts: now - 7200000, key_name: "auto-sort", route: "POST /api/agent/topics/15/archive", status: 200, summary: "archived scratch-notes", applied_id: 2 },
    { id: 3, ts: now - 7300000, key_name: "reader", route: "POST /api/agent/items", status: 403, summary: "read key on a write route", applied_id: null },
  ];
  undoers.set(1, () => {
    const t = db.topics.find((x) => x.id === 14);
    if (t) t.name = "cine-jobs-old";
  });

  const slots: (number | null)[] = [1, 2, 5, 6, 7, 9, 3, 4, null, null, 10, 8, null, null, null, null, null, null, null, null];

  const workers: Db["workers"] = {};
  for (const t of topics) for (const th of t.threads) if (th.state === "active") workers[th.id] = { state: "warm", turn: false };
  workers[6].turn = true;
  workers[9].turn = true;
  workers[11].turn = true;
  workers[7].state = "working";
  workers[8].state = "working";

  const ended: ClosedItem[] = [
    { id: 90, kind: "proposal", short: "set the kind of tulip to area", text: "Make tulip an area: it has several threads", topic_id: 1, state: "closed", line: "applied: set the kind of tulip to area", fail: false, can_run_again: false, sudo: false, by: "person", owner: "person", at: m(50) },
    { id: 91, kind: "later", short: "Import: to test with a sample file", text: "Import: check the sample file, then report back", topic_id: 1, state: "closed", line: "done by the agent: tested with Carol's file", fail: false, can_run_again: false, sudo: false, by: "agent", owner: "agent", at: m(130) },
    { id: 92, kind: "route", short: "This goes to art", text: "This goes to art", topic_id: 5, state: "closed", line: "sent to art", fail: false, can_run_again: false, sudo: false, by: "person", owner: "person", at: m(300) },
    { id: 93, kind: "later", short: "Reply · Carol (laptop)", text: "Reply · Carol (laptop)", topic_id: 9, state: "closed", line: "replied", fail: false, can_run_again: false, sudo: false, by: "person", owner: "person", at: m(1600) },
    { id: 94, kind: "later", short: "Prune the old snapshots", text: "Prune the old snapshots", topic_id: 1, state: "dismissed", line: "dismissed", fail: false, can_run_again: false, sudo: false, by: "person", owner: "person", at: m(4000) },
  ];

  return {
    ended,
    topics,
    workers,
    bg: {},
    nested: false,
    runs: null,
    runSteps: [],
    events,
    items,
    slots,
    updates: [],
    pinned: slots.map((x) => x !== null),
    applied,
    writes,
    files,
    history,
    transcripts,
    proposals: [
      { id: 1, run_id: 1, topic_id: 10, topic: "kiosk", action: "area", reason: "Recurring machine, many sessions over weeks", state: "pending", created: now },
      { id: 2, run_id: 1, topic_id: 8, topic: "music", action: "area", reason: "Ongoing music app work", state: "pending", created: now },
      { id: 3, run_id: 1, topic_id: 13, topic: "disk-report", action: "archive", reason: "Done in January, nothing since", state: "pending", created: now },
      { id: 4, run_id: 1, topic_id: 14, topic: "cine-jobs", action: "merge_into", target: "cine", reason: "Same repo, same conversation", state: "pending", created: now },
      { id: 5, run_id: 1, topic_id: 12, topic: "audit-2030-01-02", action: "rename", target: "audit-january", reason: "Date in the name hides what it is", state: "pending", created: now },
      { id: 6, run_id: 2, topic_id: null, topic: "", subject: "session_group", group_key: "~/code/web-shop", transcript_ids: "[31,32,33]", action: "attach_session", target: "nier", reason: "Same repo as the nier topic", state: "pending", created: now },
      { id: 7, run_id: 2, topic_id: null, topic: "", subject: "session_group", group_key: "scratch", transcript_ids: null, action: "cull", reason: "One-off questions, nothing kept", state: "pending", created: now },
      { id: 8, run_id: 2, topic_id: null, topic: "", subject: "session_group", group_key: "~/code/newapp", transcript_ids: "[41,42]", action: "new_topic", target: "newapp", reason: "A new project with two sessions", state: "pending", created: now },
      { id: 9, run_id: 2, topic_id: null, topic: "", subject: "session_group", group_key: "~/code/newapp-docs", transcript_ids: "[51]", action: "attach_session", target: "newapp", reason: "Docs of the new project", state: "pending", created: now },
    ],
    usage: [
      { name: "Sam", windows: [["5h", 62, 130], ["7d", 41, 6540], ["month", 102, 6540]] },
      { name: "Sam Work", windows: [["5h", 92, 55], ["7d", 71, 7320], ["month", 31, 34560]] },
    ],
    statsAccounts: 2,
    usageModel: USAGE_MODEL,
    usageUnread: false,
    usageCase: null,
    pool: poolSeed(now),
    eventId: eid,
    itemId: 100,
    turn: { n: 0, start: 0, running: false, emitted: {}, bg: [], bgInfo: [] },
    lastEnd: now,
    catchUp: {},
    tasks: [],
    taskIds: {},
    roadmap: seedRoadmap(now, events[1][0].id),
    metaOver: {},
    rules: {},
    answers: [],
    ruleId: 1,
    btwDelay: 300,
    metaPending: [],
  };
}


const NEEDS_TARGET = ["thread_of", "merge_into", "rename", "attach_session", "new_topic"];

function validateProposal(p: ProposalView): string | null {
  const target = String(p.target ?? "").trim();
  if (NEEDS_TARGET.includes(p.action) && !target) return `data.target is required for ${p.action}`;
  if (p.action === "attach_session" && !db.topics.some((t) => t.name === target)) return `no topic ${target}`;
  if (p.action === "new_topic" && db.topics.some((t) => t.name === target)) return `topic name taken: ${target}`;
  return null;
}

function describeProposal(p: ProposalView): string {
  const who = p.group_key ?? p.topic;
  return `${p.action} ${who}${p.target ? ` -> ${p.target}` : ""}`;
}

function applyProposal(p: ProposalView) {
  p.state = "accepted";
  const t = db.topics.find((x) => x.id === p.topic_id);
  const before = t ? { name: t.name, state: t.state, kind: t.kind } : null;
  let created: number | null = null;
  if (t && (p.action === "area" || p.action === "task")) t.kind = p.action;
  if (t && p.action === "archive") t.state = "archived";
  if (t && p.action === "rename" && p.target) t.name = p.target;
  if (p.action === "new_topic" && p.target) {
    created = db.topics.length + 200;
    const nt = topic(created, p.target, "active", [], "task");
    nt.threads.push(thread(created + 1000, created, p.target, "active", ""));
    nt.last_activity = Date.now();
    db.topics.push(nt);
  }
  const id = db.applied.reduce((n, a) => Math.max(n, a.id), 0) + 1;
  db.applied.push({ id, action: p.action, actor: "user", applied: Date.now(), summary: describeProposal(p), proposal_id: p.id, target: p.target ?? null, topic: p.group_key ?? p.topic, topic_id: p.topic_id });
  undoers.set(id, () => {
    if (t && before) Object.assign(t, before);
    if (created !== null) db.topics = db.topics.filter((x) => x.id !== created);
    p.state = "pending";
  });  emit("topics", { type: "topics" });
}

function mime(name: string): string {
  const e = extname(name).toLowerCase();
  return { ".html": "text/html", ".md": "text/markdown", ".png": "image/png", ".txt": "text/plain" }[e] ?? "application/octet-stream";
}

const previews = new Map<string, { name: string; data: Buffer; expires: number }>();

async function rawBody(req: IncomingMessage): Promise<Buffer> {
  const chunks: Buffer[] = [];
  for await (const c of req) chunks.push(c as Buffer);
  return Buffer.concat(chunks);
}

const FILES: Record<number, string[]> = {
  1: ["report.timer", "report.service", "README.md", "pending/enable-linger.sh"],
  5: ["src/workers.rs", "src/hook.rs", "src/transcript.rs", "Cargo.toml", "README.md"],
};

function lastActivity(thread: number): number | null {
  const ts = (db.events[thread] ?? []).filter((e) => ["user_text", "assistant_text", "button"].includes(e.kind)).map((e) => e.ts);
  return ts.length ? Math.max(...ts) : null;
}

function findThread(id: number): { thread: FThread; topic: FTopic } | null {
  for (const t of db.topics) {
    const th = t.threads.find((x) => x.id === id);
    if (th) return { thread: th, topic: t };
  }
  return null;
}

function addEvent(t: number, kind: string, body: unknown, role: string, from_app?: RawEvent["from_app"]): RawEvent {
  const list = (db.events[t] ??= []);
  const ev: RawEvent = { id: db.eventId++, thread_id: t, seq: (list.length ? list[list.length - 1].seq : 0) + 1, ts: Date.now(), kind, role, body, ...(from_app ? { from_app } : {}) };
  list.push(ev);
  emit("event", { type: "event", thread_id: t, event: ev });
  if (kind === "assistant_text") {
    const f = findThread(t);
    const text = String((body as { text: string }).text);
    if (f && text) f.thread.last_line = text.split("\n")[0];
  }
  return ev;
}

function setDelivery(t: number, ev: RawEvent, state: string, error?: string) {
  const b = ev.body as Record<string, unknown>;
  b.delivery = state;
  if (error) b.error = error;
  else delete b.error;
  emit("delivery", { type: "delivery", thread_id: t, event_id: ev.id, state, error: error ?? null });
}

function setRead(t: number, ev: RawEvent) {
  const b = ev.body as Record<string, unknown>;
  b.read_at = Date.now();
  b.read_by = "echo";
  emit("delivery", { type: "delivery", thread_id: t, event_id: ev.id, state: "read", error: null });
}

function delivered(t: number, ev: RawEvent) {
  setDelivery(t, ev, "delivered");
  const unread = hooks.holdRead;
  later(250, () => {
    if (!unread) setRead(t, ev);
  });
}

function setWorker(id: number, state: WorkerState) {
  const w = (db.workers[id] ??= { state: "warm", turn: false });
  if (w.state === "working" && state !== "working") w.turn = true;
  if (state === "working") w.turn = false;
  w.state = state;
  emit("worker", { type: "worker", thread_id: id, state });
}

const isPending = (i: Item) => i.kind === "permission" || i.kind === "question";

const DEFAULT_LABELS: Record<string, string> = { allow: "Allow", deny: "Deny", yes: "Yes", no: "No", done: "Done", accept: "Accept", refuse: "Refuse" };

function labelOf(item: Item, id: string | null | undefined): string {
  if (!id) return "";
  return item.choices?.find((c) => c.id === id)?.label ?? DEFAULT_LABELS[id] ?? id;
}

function publish(item: Item) {
  emit("item", { type: "item", ...item });
}

function closeItem(item: Item, line: string, fail = false, log: string[] = [], by: ClosedItem["by"] = "person", state: ClosedItem["state"] = "closed") {
  item.state = "closed";
  item.closed = { line, fail, blocking: item.blocking, log };
  db.ended.unshift({ id: item.id, kind: item.kind, short: item.short, text: item.text, topic_id: item.topic_id, state, line, fail, can_run_again: fail && item.kind === "script", sudo: item.sudo ?? false, by, owner: item.owner ?? "person", at: Date.now() });
  item.selected = null;
  publish(item);
  if (isPending(item)) emit("pending", { type: "pending", pending_id: item.id, thread_id: item.thread_id, kind: item.kind, open: false });
}

function resultLine(item: Item): string {
  const sel = item.selected;
  const label = labelOf(item, sel?.choice);
  return sel?.note ? (label ? `${item.short}: ${label} (note: ${sel.note})` : `${item.short}: ${sel.note}`) : `${item.short}: ${label}`;
}

function deliver(topicId: number, rows: Item[], also?: string) {
  if (!rows.length) return 0;
  const thread = rows[0].thread_id;
  const lines = rows.map((r) => ({ id: r.id, line: resultLine(r) }));
  const said = (r: Item) => {
    const label = labelOf(r, r.selected?.choice);
    const note = r.selected?.note;
    return `Item #${r.id}: ${note ? (label ? `${label} (note: ${note})` : note) : label}`;
  };
  const text = `My answers in Nier:\n${rows.map((r) => `- ${said(r)}`).join("\n")}${also ? `\nAlso: ${also}` : ""}\n\nThe items the person's answers refer to:\n${rows.map((r) => `- Item #${r.id} (${r.kind}): "${r.short}".`).join("\n")}`;
  addEvent(thread, "results", { text, items: lines, also }, "system");
  for (const r of rows) closeItem(r, lines.find((l) => l.id === r.id)!.line);
  void topicId;
  return rows.length;
}

const outboxOf = (topic: number) => db.items.filter((i) => i.topic_id === topic && i.state === "selected");

function agentReact(item: Item, ans: string, note: string | null = null) {
  const t = item.thread_id;
  setWorker(t, "working");
  later(500, () => {
    if (item.kind === "permission") {
      if (ans.startsWith("allow")) {
        const id = `p${item.id}`;
        addEvent(t, "tool_call", { id, name: "Bash", input: { command: (item.cmd ?? "").split("\n")[0] } }, "assistant");
        addEvent(t, "tool_result", { tool_use_id: id, content: "ran: " + (item.cmd ?? ""), is_error: false }, "user");
        addEvent(t, "assistant_text", { text: `Ran it: ${item.short}.` }, "assistant");
      } else {
        addEvent(t, "assistant_text", { text: `Understood, I did not run it: ${item.short}.` }, "assistant");
      }
    } else if (note?.startsWith("The user wants to talk")) {
      addEvent(t, "assistant_text", { text: "Sure, what would you like to discuss?" }, "assistant");
    } else {
      addEvent(t, "assistant_text", { text: `Got it, ${item.short}: ${labelOf(item, ans)}.` }, "assistant");
    }
    setWorker(t, "warm");
  });
}

interface ToolDef { at: number; name: string; arg: string; agents?: boolean; res: string; out: string[] }
const TOOLS: ToolDef[] = [
  { at: 0.5, name: "Agent", arg: "Map the worker spawn and hook paths", agents: true, res: "3 sub-agents", out: [] },
  { at: 1, name: "Read", arg: "src/workers.rs", res: "212 lines", out: ["212 lines"] },
  { at: 6, name: "Bash", arg: "cargo test --workspace", res: "5 passed", out: ["Compiling nier-engine v0.1.0", "Running unittests src/lib.rs", "test paste_roundtrip ... ok", "test transcript_follow ... ok", "test hook_permission ... ok"] },
  { at: 12, name: "Read", arg: "src/hook.rs", res: "148 lines", out: ["148 lines"] },
  { at: 13, name: "Bash", arg: "cargo test paste_roundtrip", res: "1 passed", out: ["running 1 test", "test paste_roundtrip ... ok", "test result: ok. 1 passed"] },
];

interface AgDef { id: string; type: string; desc: string; prompt: string; model: string; start: number; end: number; tok: number; failOnEven?: boolean; tr: { at: number; m?: string; tool?: string; arg?: string; res?: string; out?: string }[] }
const AG: AgDef[] = [
  { id: "c", type: "Explore", desc: "Find the worker spawn code", prompt: "Find where worker processes are spawned in the nier engine and report the file and line.", model: "Haiku", start: 0.5, end: 5, tok: 1800, tr: [
    { at: 0.6, m: "Looking for where workers are spawned." },
    { at: 1.5, tool: "Grep", arg: "spawn_worker", res: "2 matches", out: "src/workers.rs:41  fn spawn_worker(\nsrc/main.rs:88  spawn_worker(cfg)" },
    { at: 3, tool: "Read", arg: "src/workers.rs", res: "212 lines", out: "212 lines" },
    { at: 4.8, m: "Workers start in src/workers.rs:41 and are created once, from main.rs:88." }] },
  { id: "a", type: "Explore", desc: "Map the hook call sites", prompt: "List every call site of the permission hook and say which ones block waiting for an answer.", model: "Haiku", start: 1, end: 16, tok: 4600, tr: [
    { at: 1.2, m: "Searching for every place the permission hook is called." },
    { at: 3, tool: "Grep", arg: "permission_hook", res: "3 matches", out: "src/hook.rs:12\nsrc/engine.rs:77\nsrc/engine.rs:140" },
    { at: 7, tool: "Read", arg: "src/engine.rs", res: "301 lines", out: "301 lines" },
    { at: 12, tool: "Read", arg: "src/hook.rs", res: "148 lines", out: "148 lines" },
    { at: 15.5, m: "Three call sites. Only engine.rs:140 waits for an answer." }] },
  { id: "b", type: "Review", desc: "Check transcript parser edge cases", prompt: "Review the transcript parser for partial lines, split unicode and slow follow behavior, and run its tests.", model: "Sonnet", start: 3, end: 19, tok: 7900, failOnEven: true, tr: [
    { at: 3.2, m: "Reading the parser and its tests." },
    { at: 5, tool: "Read", arg: "src/transcript.rs", res: "264 lines", out: "264 lines" },
    { at: 9, tool: "Bash", arg: "cargo test transcript", res: "2 passed", out: "running 6 tests\ntest partial_line ... ok\ntest unicode_split ... ok" },
    { at: 14, tool: "Bash", arg: "cargo test transcript --release", res: "running", out: "test slow_follow ... running for over 60 seconds" },
    { at: 18.5, m: "Parser handles partial lines and split unicode. The slow follow test needs a look." }] },
];

const TASK_TEXTS = ["Map the worker spawn path", "Run the transcript tests", "Report what needs a look"];
const TASK_STARTS = [0, 6, 12];

function tasksAt(e: number): Db["tasks"] {
  return TASK_TEXTS.map((text, i) => {
    const next = TASK_STARTS[i + 1] ?? TURN_LEN;
    const state = e < TASK_STARTS[i] ? "todo" : e < next ? "run" : "done";
    return { id: String(i + 1), text, state, progress: state === "run" ? Math.floor(((e - TASK_STARTS[i]) / (next - TASK_STARTS[i])) * 5) : null, note: state === "run" ? "working on it" : null };
  });
}

function metaFor(threadId: number): WorkerMeta {
  const f = findThread(threadId);
  const model = f?.thread.model ?? "opus";
  const used = 68000;
  const base: WorkerMeta = {
    model_id: `claude-${model}-4-7`,
    model_name: model,
    effort: f?.thread.effort ?? "medium",
    ctx_used: used,
    ctx_size: 200000,
    ctx_pct: 34,
    cache_warm: true,
    cache_expires_at: Date.now() + 4 * 60000,
    source: "status",
  };
  return { ...base, ...db.metaOver[threadId] };
}

function emitMeta(threadId: number) {
  emit("worker_meta", { type: "worker_meta", thread_id: threadId, meta: metaFor(threadId) });
}

function syncTasks(list: Db["tasks"]) {
  if (JSON.stringify(list) === JSON.stringify(db.tasks)) return;
  db.tasks = list;
  emit("tasks", { type: "tasks", thread_id: WORKING_THREAD, tasks: list });
  taskItems(WORKING_THREAD, list);
}

function taskItems(threadId: number, lines: Db["tasks"]) {
  const f = findThread(threadId);
  if (!f) return;
  const mine = db.items.filter((i) => i.thread_id === threadId && db.taskIds[`${threadId}:${i.id}`] !== undefined);
  const byLine = new Map(mine.map((i) => [db.taskIds[`${threadId}:${i.id}`], i]));
  for (const x of lines) {
    let item = byLine.get(x.id);
    if (!item) {
      if (x.state === "done") continue;
      item = { id: db.itemId++, kind: "later", text: x.text, short: x.text, topic_id: f.topic.id, thread_id: threadId, blocking: false, created: Date.now(), state: "open", owner: "agent", choices: [{ id: "done", label: "Done" }], allow_other: false, sudo: false, topic_closed: false, selected: null };
      db.taskIds[`${threadId}:${item.id}`] = x.id;
      db.items.push(item);
    }
    Object.assign(item, { text: x.text, task_state: x.state === "run" ? "run" : "todo", progress: x.progress ?? null, task_note: x.note ?? null });
    if (x.state === "done") closeItem(item, `done by the agent: ${x.text}`, false, [], "agent");
    else publish(item);
  }
}

function elapsed(): number {
  return db.turn.running ? (Date.now() - db.turn.start) / 1000 : TURN_LEN + 1;
}

const VERBS: [number, string][] = [[0, "Mapping the code"], [6, "Running tests"], [12, "Checking the hook"], [17, "Waiting for sub-agents"]];

function buildActivity(): ActivityView {
  const e = elapsed();
  const tools: ActivityTool[] = [];
  for (const t of TOOLS) {
    if (e < t.at) continue;
    let shown = t.out;
    if (t.name === "Bash") shown = t.out.filter((_, k) => e >= t.at + 1 + k * 1.3);
    const running = t.name === "Bash" && shown.length < t.out.length;
    tools.push({ id: `t${t.at}`, name: t.name, arg: t.arg, res: running ? (shown[shown.length - 1] ?? "") : t.res, out: shown, running, background: false });
  }
  return { thread_id: WORKING_THREAD, running: true, verb: VERBS.filter((v) => e >= v[0]).pop()![1], started: db.turn.start, elapsed_ms: Math.round(e * 1000), tokens: Math.round(2900 + e * 60), queued: 0, tools };
}

function bgAgents(thread: number): SubAgent[] {
  return Array.from({ length: db.bg[thread] ?? 0 }, (_, i) => ({
    id: `${thread}bg${i}`, thread_id: thread, type: "Explore", desc: `background check ${i + 1}`, prompt: "Run in the background.", model: "haiku", state: "running" as const,
    started: Date.now() - 60000, ended: null, effort: "", depth: 1, active_ms: 60000, active_until: null, last_active: 0, turns: 1, tokens: 0, input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, background: true, now: "running in the background",
  }));
}

function nestedAgents(): SubAgent[] {
  const now = Date.now();
  const hour = 3600_000;
  const one = (id: string, desc: string, model: string, state: SubAgent["state"], age: number, active: number, tokens: number, parent?: string): SubAgent => ({
    id: `${WORKING_THREAD}-${id}`, thread_id: WORKING_THREAD, type: "general-purpose", desc, parent: parent && `${WORKING_THREAD}-${parent}`, depth: parent ? 2 : 1,
    prompt: `Model choice: ${model}, effort medium\n${desc}.`, model, effort: "medium", state, started: now - age, ended: state === "running" ? null : now - age + active * 3,
    active_ms: active, active_until: state === "running" ? now - 30_000 : null, last_active: state === "running" ? now - 30_000 : now - age + active * 3, turns: parent ? 1 : 3,
    tokens, input_tokens: 40, output_tokens: 900, cache_read_tokens: tokens * 3, cache_write_tokens: 500, background: true, now: state,
  });
  return [
    one("lead", "Plan and drive the engine switch", "opus", "done", 22 * hour, 5 * hour, 182_400),
    one("route", "Code agent engine-switch route", "sonnet", "done", 21 * hour, 4 * hour + 45 * 60_000, 143_000, "lead"),
    one("folded", "Code app messages folded", "sonnet", "failed", 20 * hour, 72 * 60_000, 61_200, "lead"),
    one("review", "Blind review of the provided diff files", "sol", "running", 25 * 60_000, 12 * 60_000, 9_800, "lead"),
    one("solo", "Map the hook call sites", "haiku", "done", 30 * 60_000, 4 * 60_000, 4_600),
  ];
}

function runAgents(): SubAgent[] {
  const now = Date.now();
  const one = (n: number, desc: string, engine: string, model: string, state: SubAgent["state"], active: number, tokens: number, more: Partial<SubAgent> = {}): SubAgent => ({
    id: `${WORKING_THREAD}-run${n}`, thread_id: WORKING_THREAD, type: "sub-agent", kind: "agent", desc, prompt: `${desc}. Change nothing.`, model, effort: "low", depth: 1, state,
    started: now - active, ended: state === "running" || state === "queued" ? null : now, active_ms: active, active_until: null, last_active: now, turns: 1,
    tokens, input_tokens: 40, output_tokens: 90, cache_read_tokens: 0, cache_write_tokens: 0, background: true, now: state,
    engine, access: "read", network: false, folder: "/home/u/.local/share/nier/topics/7", can_stop: state === "running" || state === "queued", ...more,
  });
  return [
    one(1, "Review the payment form", "codex", "gpt-6-astra", "running", 130_000, 48_000, { agreed_words: "yes, ask Codex to review it" }),
    { ...one(2, "Explore the test folder", "claude-code", "haiku", "running", 12_000, 6_000), id: `${WORKING_THREAD}-own`, type: "Explore", access: null, folder: null, can_stop: false },
    one(3, "Write the migration notes", "claude-code", "opus", "queued", 0, 0, { access: "work", turns: 0, reason: "waiting for memory: needs 0.5 GB, 0.3 GB free" }),
    one(4, "Check the French wording", "codex", "gpt-6-astra", "failed", 8_000, 3_000, { network: null, reason: "You\u2019ve hit your usage limit \u00b7 resets 3pm", agreed_words: "yes, ask Codex to review it" }),
    one(5, "Try the upload twice", "claude-code", "sonnet", "stopped", 30_000, 9_000, { access: "full", network: true, answered_by: "sonnet-5-5" }),
    one(6, "List the unused styles", "claude-code", "haiku", "done", 62_000, 22_000, { answered_by: "gpt-other" }),
    one(7, "Count the test files", "codex", "gpt-6-astra", "done", 9_000, 4_000, { access: "full", network: true, managed_profile: "example-profile" }),
  ];
}

function runSteps(): SubAgentStep[] {
  return [{ m: "I will read the form and the two places that call it." }, { tool: "Read", arg: "src/pay/PaymentForm.tsx", res: "212 lines", out: "212 lines" }, ...db.runSteps];
}

function bgCount(thread: number): number {
  return thread === WORKING_THREAD ? buildAgents().filter((a) => a.background && a.state === "running").length : (db.bg[thread] ?? 0);
}

function buildAgents(): SubAgent[] {
  const out: SubAgent[] = [];
  const turnStart = db.turn.start;
  for (let n = db.turn.n; n >= 1; n--) {
    const runningTurn = n === db.turn.n && db.turn.running;
    const te = runningTurn ? elapsed() : TURN_LEN + 1;
    const startMs = runningTurn ? turnStart : db.lastEnd - (TURN_LEN + 1) * 1000 * (db.turn.n - n + 1);
    for (const d of AG) {
      if (runningTurn && te < d.start) continue;
      const done = te >= d.end;
      const state: SubAgent["state"] = done ? (d.failOnEven && n % 2 === 0 ? "failed" : "done") : "running";
      const upto = Math.min(te, d.end);
      const step = [...d.tr].filter((x) => x.at <= upto).pop();
      out.push({
        id: `${n}${d.id}`, thread_id: WORKING_THREAD, type: d.type, desc: d.desc, prompt: d.prompt, model: d.model, effort: "medium", depth: 1, state,
        started: startMs + d.start * 1000, ended: done ? startMs + d.end * 1000 : null,
        active_ms: (upto - d.start) * 1000, active_until: done ? null : startMs + upto * 1000, last_active: startMs + upto * 1000, turns: 1,
        tokens: d.tok * Math.min(1, (upto - d.start) / (d.end - d.start)), input_tokens: 40, output_tokens: Math.round(d.tok / 10), cache_read_tokens: d.tok * 3, cache_write_tokens: Math.round(d.tok / 2), background: false,
        now: state !== "running" ? state : step ? (step.m ?? `${step.tool} ${step.arg}`) : "starting",
      });
    }
    for (const b of db.turn.bgInfo) {
      if (b.n !== n) continue;
      out.push({ id: `${n}bg${b.at}`, thread_id: WORKING_THREAD, type: "Background", desc: b.arg, prompt: "Run a background command.", model: "shell", effort: "", depth: 0, state: runningTurn ? "running" : "done", started: startMs + b.at * 1000, ended: runningTurn ? null : startMs + TURN_LEN * 1000, active_ms: 0, active_until: null, last_active: 0, turns: 0, tokens: 0, input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, background: true, now: "running in the background", kind: "shell" });
    }
  }
  return out;
}

function transcriptOf(id: string): SubAgentStep[] {
  const m = /^(\d+)(?:bg(.+)|(.+))$/.exec(id);
  if (!m) return [];
  if (m[2]) {
    const b = db.turn.bgInfo.find((x) => String(x.at) === m[2]);
    return b ? [{ tool: "Bash", arg: b.arg, res: "running", out: b.out.join("\n") }] : [];
  }
  const def = AG.find((d) => d.id === m[3]);
  if (!def) return [];
  const n = Number(m[1]);
  const runningTurn = n === db.turn.n && db.turn.running;
  const upto = runningTurn ? Math.min(elapsed(), def.end) : def.end;
  const steps: SubAgentStep[] = def.tr.filter((x) => x.at <= upto).map((x) => (x.m ? { m: x.m } : { tool: x.tool, arg: x.arg, res: x.res, out: x.out }));
  return steps;
}

function startTurn() {
  if (db.turn.running) return;
  db.turn.n++;
  db.turn.start = Date.now();
  db.turn.running = true;
  db.turn.bg = [];
  db.turn.emitted = {};
  setWorker(WORKING_THREAD, "working");
  syncTasks(tasksAt(0));
  emit("activity", { type: "activity", ...buildActivity() });
  emit("subagents", { type: "subagents", thread_id: WORKING_THREAD, agents: buildAgents() });
}

function turnTools() {
  const e = elapsed();
  for (const [i, x] of TOOLS.entries()) {
    const st = db.turn.emitted[i] ?? 0;
    const id = `T${db.turn.n}-${i}`;
    if (e >= x.at && st < 1) {
      addEvent(WORKING_THREAD, "tool_call", { id, name: x.name, input: x.name === "Bash" ? { command: x.arg } : x.name === "Agent" ? { description: x.arg } : { file_path: x.arg } }, "assistant");
      db.turn.emitted[i] = 1;
    }
    const doneAt = x.name === "Bash" ? x.at + 1 + x.out.length * 1.3 : x.at;
    if (e >= doneAt && (db.turn.emitted[i] ?? 0) < 2) {
      addEvent(WORKING_THREAD, "tool_result", { tool_use_id: id, content: x.out.join("\n") || x.res, is_error: false }, "user");
      db.turn.emitted[i] = 2;
    }
  }
}

function proposalName(item: Item): string {
  const m = /\(([^)]+)\)/.exec(item.text);
  return m ? m[1] : item.short;
}

function findTopicName(id: number): string {
  return db.topics.find((t) => t.id === id)?.name ?? "";
}

function workingThreadId(id: number): boolean {
  return db.workers[id]?.state === "working";
}

function flushHeld(id: number): number {
  const text = held.map((h) => h.text).join("\n\n");
  held = [];
  emit("held", { type: "held", thread_id: id, items: [] });
  const ev = addEvent(id, "user_text", { text, shell: false, queued: false, delivery: "delivered" }, "user");
  reply(id, text);
  return ev.id;
}

function endTurn(interrupted: boolean) {
  turnTools();
  syncTasks(interrupted ? tasksAt(elapsed()) : tasksAt(TURN_LEN));
  const pend = db.metaPending.splice(0);
  db.turn.running = false;
  db.lastEnd = Date.now();
  const t = WORKING_THREAD;
  if (interrupted) addEvent(t, "notice", { text: "Interrupted" }, "system");
  addEvent(t, "assistant_text", { text: interrupted ? "Interrupted. Tests 1 to 3 pass, test 4 was running." : "Test 4 passes: the hook waits and the answer comes back through it. Sub-agents found three hook call sites; the slow transcript test needs a look." }, "assistant");
  setWorker(t, "warm");
  if (held.length) flushHeld(t);
  for (const p of pend) emitMeta(p);
  emit("activity", { type: "activity", thread_id: t, running: false, verb: "", started: 0, elapsed_ms: 0, tokens: 0, queued: 0, tools: [] });
  emit("subagents", { type: "subagents", thread_id: t, agents: buildAgents() });
}

setInterval(() => {
  if (db.turn.running) {
    if (elapsed() >= TURN_LEN) endTurn(false);
    else {
      turnTools();
      syncTasks(tasksAt(elapsed()));
      emit("activity", { type: "activity", ...buildActivity() });
      emit("subagents", { type: "subagents", thread_id: WORKING_THREAD, agents: buildAgents() });
    }
  } else if (AUTO && (Date.now() - db.lastEnd) / 1000 >= IDLE) {
    startTurn();
  }
}, 500);

const FAKE_NIER_COMMANDS: [string, string, boolean][] = [
  ["compact", "Summarize the conversation to free context", false],
  ["clear", "Start a fresh conversation", false],
  ["status", "Show engine, model and usage", false],
  ["cost", "Show points spent in this topic", false],
  ["agents", "Browse sub-agents and background tasks", true],
  ["help", "Show all shortcuts", true],
  ["rewind", "Go back to an earlier message", true],
  ["resume", "Resume an earlier conversation", true],
  ["tasks", "Show sub-agents and background tasks", true],
  ["roadmap", "Show the road map of the tasks", true],
  ["btw", "Ask a side question without adding it to the conversation", true],
  ["context", "Show how full the context is", true],
  ["permissions", "Set the permission mode: default, accept edits, plan, auto", true],
];
const FAKE_SKILLS: [string, string][] = [
  ["cine", "Review and close Cine issues"],
  ["camera", "Clean up the media library"],
  ["config", "Change device config"],
];
const FAKE_BLOCKED = ["memory", "settings", "hooks", "mcp", "login", "doctor"];

function slashName(text: string): string | null {
  const m = /^\/([a-z0-9:_-]+)(\s|$)/.exec(text);
  return m ? m[1] : null;
}

function shellOutput(cmd: string, cwd: string) {
  if (cmd.startsWith("git ")) return { stdout: "", stderr: "fatal: not a git repository (or any of the parent directories): .git\n", cwd };
  if (cmd === "true") return { stdout: "", stderr: "", cwd };
  const seq = /^seq (\d+)$/.exec(cmd);
  if (seq) return { stdout: Array.from({ length: Number(seq[1]) }, (_, i) => String(i + 1)).join("\n") + "\n", stderr: "", cwd };
  return { stdout: `ran: ${cmd}\n`, stderr: "", cwd };
}

function reply(threadId: number, text: string) {
  const f = findThread(threadId);
  if (!f) return;
  if (threadId === WORKING_THREAD && db.turn.running) return;
  if (hooks.holdReply) return;
  if (text.startsWith("!")) {
    later(150, () => addEvent(threadId, "shell_output", shellOutput(text.slice(1).trim(), `/home/u/.local/share/nier/topics/${f.topic.id}`), "tool"));
    return;
  }
  setWorker(threadId, "working");
  later(700, () => {
    if (text.startsWith("/")) addEvent(threadId, "notice", { text: `${text.split(/\s+/)[0]} done (fake engine)` }, "system");
    else addEvent(threadId, "assistant_text", { text: `Echo: ${text}` }, "assistant");
    setWorker(threadId, "warm");
  });
}

function simulate(kind?: string) {
  const sims = [
    { topic: 10, thread: 12, kind: "check" as const, text: "Does the kiosk page open on the phone?", short: "kiosk page opens", blocking: true },
    { topic: 1, thread: 1, kind: "later" as const, text: "Delete the old report.service.bak when the new run passes", short: "deleted report.service.bak", blocking: false },
    { topic: 6, thread: 8, kind: "decision" as const, text: "Should free resets count as bonus points?", short: "free resets count as bonus", blocking: false },
  ];
  const s = kind === "here" ? sims[1] : kind === "other" ? sims[0] : sims[db.itemId % sims.length];
  const item: Item = {
    id: db.itemId++, kind: s.kind, text: s.text, short: s.short, topic_id: s.topic, thread_id: s.thread, blocking: s.blocking, created: Date.now() - 60000,
    state: "open", choices: s.kind === "later" ? [{ id: "done", label: "Done" }] : [], allow_other: s.kind !== "later", sudo: false, topic_closed: false, selected: null,
  };
  db.items.unshift(item);
  if (s.blocking && !db.slots.includes(s.topic)) {
    const i = db.slots.indexOf(null);
    if (i >= 0) db.slots[i] = s.topic;
    emit("slots", { type: "slots", slots: db.slots, pinned: db.pinned });
  }
  publish(item);
  return item;
}

async function body(req: IncomingMessage): Promise<Record<string, unknown>> {
  const chunks: Buffer[] = [];
  for await (const c of req) chunks.push(c as Buffer);
  const s = Buffer.concat(chunks).toString();
  return s ? (JSON.parse(s) as Record<string, unknown>) : {};
}

function usageView(): UsageView {
  if (fakeOptions.list.some((o) => o.id === "usage" && o.ticked === false)) return { engines: [], off: true };
  if (db.usageCase) return headerCase(db.usageCase);
  const now = Date.now();
  const all = { none_available: false, out: [] };
  if (db.usageModel === "sign_in" || db.usageModel === "api_key") {
    const plain = (key: string, label: string, kind: "read" | "api_key") => ({ key, label, from: "sign_in" as const, left_pct: kind === "read" ? 59 : null, status: kind === "read" ? ("green" as const) : ("unknown" as const), why: null, ...all, accounts: [{ name: null, state: { kind }, read_at: Date.now(), windows: kind === "read" ? [{ key: "7d", used_pct: 41, resets_at: Date.now() + 4 * 86_400_000 }] : [] }], pool: null });
    return { engines: db.usageModel === "api_key" ? [plain("claude", "Claude", "api_key")] : [plain("claude", "Claude", "read"), plain("codex", "OpenAI", "read")] };
  }
  if (db.usageModel === "tokens") {
    if (db.usageUnread) return { engines: [{ key: "claude", label: "Claude", from: "sign_in", left_pct: null, status: "unknown", why: "no reading yet", accounts: [{ name: null, state: { kind: "read" }, read_at: null, windows: [] }], pool: null, ...all }] };
    const windows = [{ key: "5h", used_pct: 23.5, resets_at: now + 130 * 60_000 }, { key: "7d", used_pct: 41.2, resets_at: now + 4 * 86_400_000 }];
    return { engines: [{ key: "claude", label: "Claude", from: "sign_in", left_pct: 58.8, status: "green", why: null, accounts: [{ name: null, state: { kind: "read" }, read_at: now, windows }], pool: null, ...all }] };
  }
  if (db.usageModel === "pool") {
    const labels: Record<string, string> = { claude: "Claude", codex: "OpenAI", antigravity: "Gemini" };
    const order = Object.keys(labels);
    const families = [...db.pool.families].sort((a, b) => order.indexOf(a.name) - order.indexOf(b.name));
    return { engines: families.map((f) => ({ key: f.name, label: labels[f.name], from: "pool", left_pct: f.forecast ? f.forecast.left_accounts * 100 : null, status: f.status, why: f.why, accounts: [], pool: f, none_available: f.total === 0 || f.serving === 0, out: [] })) };
  }
  const accounts = db.usage.map((a) => ({ name: a.name, state: { kind: "read" as const }, read_at: now, windows: a.windows.map(([key, used_pct, min]) => ({ key, used_pct, resets_at: now + min * 60_000 + 59_000 })) }));
  return { engines: [{ key: "claude", label: "Claude", from: "proxy", left_pct: 88, status: "amber", why: "the best account has used 62% of its 5 hours", accounts, pool: null, ...all }] };
}

function json(res: ServerResponse, code: number, data: unknown) {
  res.writeHead(code, { "Content-Type": "application/json" });
  res.end(data === undefined ? "" : JSON.stringify(data));
}

const MIME: Record<string, string> = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".json": "application/json", ".webmanifest": "application/manifest+json" };

function serveStatic(req: IncomingMessage, res: ServerResponse) {
  const url = new URL(req.url ?? "/", "http://x");
  let p = normalize(join(DIST, decodeURIComponent(url.pathname)));
  if (!p.startsWith(DIST)) p = join(DIST, "index.html");
  if (!existsSync(p) || statSync(p).isDirectory()) p = join(DIST, "index.html");
  if (!existsSync(p)) {
    res.writeHead(404);
    res.end("dist missing: run npm run build");
    return;
  }
  res.writeHead(200, { "Content-Type": MIME[extname(p)] ?? "application/octet-stream" });
  createReadStream(p).pipe(res);
}

/** The nier-update topic and the conversation of its version, made once per reset. */
function updateConversation(): number {
  const found = db.topics.find((t) => t.name === "nier-update");
  if (found) return found.threads[0].id;
  const id = db.topics.reduce((n, t) => Math.max(n, t.id), 0) + 1;
  const tid = db.topics.flatMap((t) => t.threads).reduce((n, t) => Math.max(n, t.id), 0) + 1;
  db.topics.push(topic(id, "nier-update", "active", [thread(tid, id, "Update 0.2.1", "active", "")]));
  db.events[tid] = [];
  const free = db.slots.indexOf(null);
  if (free >= 0) db.slots[free] = id;
  emit("slots", { type: "slots", slots: db.slots, pinned: db.pinned });
  return tid;
}

async function handle(req: IncomingMessage, res: ServerResponse) {
  const url = new URL(req.url ?? "/", "http://x");
  const path = url.pathname;
  const m = req.method ?? "GET";
  let r: RegExpExecArray | null;

  if (boot && path.startsWith("/api/")) return json(res, 503, boot);

  if (path === "/api/stream") {
    res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" });
    res.write(`event: hello\ndata: ${JSON.stringify({ type: "hello", build: "fake", api: 1, disk: diskState })}\n\n`);
    clients.add(res);
    const hb = setInterval(() => res.write(": ping\n\n"), 15000);
    req.on("close", () => {
      clearInterval(hb);
      clients.delete(res);
    });
    return;
  }

  if (path === "/dev/clients") return json(res, 200, { count: clients.size });
  if (path.startsWith("/dev/")) {
    const b = await body(req);
    if (path === "/dev/reset") {
      timers.forEach(clearTimeout);
      timers.clear();
      undoers.clear();
      scriptExits.clear();
      db = seed();
      sent = [];
      poolPending = 0;
      hooks.delay = 0;
      hooks.failDelivery = false;
      hooks.holdDelivery = false;
      hooks.holdRead = false;
      hooks.holdReply = false;
      hooks.failPost = 0;
      clientEvents.clear();
      hooks.hold = false;
      Object.assign(diskState, { full: false, low: false, free_bytes: 50 * 1024 ** 3, path: "/" });
      Object.assign(update, { enabled: false, current: "fake", latest: null, available: false, state: null });
      Object.assign(me, { read_only: false, mirror: false, as_of: null, host_label: null, phone: false });
      boot = null;
      resetOptions();
      resetPhones();
      resetRules();
      resetListeners();
      held = [];
      heldId = 1;
      failing.clear();
      for (const c of clients) c.end();
      clients.clear();
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/no-topics") {
      db.topics = db.topics.filter((t) => t.kind === "chat");
      db.items = [];
      db.slots = db.slots.map(() => null);
      db.pinned = db.slots.map(() => false);
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/phones") {
      if (typeof b.join === "string") {
        addPhone(b.join);
        emit("phone", { type: "phone", name: b.join });
        return json(res, 200, { ok: true });
      }
      setPhones(b);
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/listeners") {
      setListeners(b);
      // A merge moves listeners and only says that the topics changed.
      if (b.merged) emit("topics", { type: "topics" });
      else for (const topic of new Set(fakeListeners.list.map((l) => l.topic_id))) emit("listeners", { type: "listeners", topic_id: topic });
      return json(res, 200, { sent: fakeListeners.sent, pasted: fakeListeners.pasted });
    }
    if (path === "/dev/options") {
      setOptions(b);
      return json(res, 200, { saved: fakeOptions.saved, options: fakeOptions.list });
    }
    if (path === "/dev/rules") return json(res, 200, { saved: fakeRules.saved });
    if (path === "/dev/rules-read") {
      readFakeRepo(b.read === true);
      emit("rules", {});
      return json(res, 200, {});
    }
    if (path === "/dev/boot") {
      if (b.off) {
        boot = null;
        return json(res, 200, { ok: true });
      }
      boot = { ok: false, phase: "migrating", step: b.step, since: Date.now(), done: b.done, total: b.total, pending: b.pending, pid: 1, build: "fake", api: 1, error: "the database is being updated" };
      for (const c of clients) c.end();
      clients.clear();
      return json(res, 200, boot);
    }
    if (path === "/dev/usage") {
      db.usageModel = b.model === "pool" || b.model === "tokens" || b.model === "sign_in" || b.model === "api_key" ? b.model : "accounts";
      db.usageUnread = b.unread === true;
      db.usageCase = typeof b.case === "string" ? b.case : null;
      db.usageUnpriced = b.unpriced === true;
      fakePlanPrices.splice(0);
      if (typeof b.price === "number") saveFakePlanPrice("claude", b.price, "$");
      db.statsAccounts = typeof b.accounts === "number" ? b.accounts : 2;
      if (b.claude) Object.assign(db.pool.families.find((f) => f.name === "claude")!, b.claude);
      poolPending = typeof b.pending === "number" ? b.pending : 0;
      return json(res, 200, { model: db.usageModel });
    }
    if (path === "/dev/me") {
      Object.assign(me, b);
      if (b.snapshot === true && me.as_of !== null) emit("snapshot", { as_of: me.as_of });
      delete (me as Record<string, unknown>).snapshot;
      return json(res, 200, me);
    }
    if (path === "/dev/update") {
      Object.assign(update, b);
      return json(res, 200, update);
    }
    if (path === "/dev/delay") {
      hooks.delay = Number(b.ms ?? 0);
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/nested") {
      db.nested = true;
      emit("subagents", { type: "subagents", thread_id: WORKING_THREAD, agents: nestedAgents() });
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/runs") {
      db.runs = runAgents();
      emit("subagents", { type: "subagents", thread_id: WORKING_THREAD, agents: db.runs });
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/run-step") {
      db.runSteps.push({ tool: "Bash", arg: String(b.arg), res: "3 lines", out: "3 lines" });
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/bg") {
      const thread = Number(b.thread_id);
      db.bg[thread] = Number(b.running);
      emit("subagents", { type: "subagents", thread_id: thread, agents: bgAgents(thread) });
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/catch-up") {
      const thread = Number(b.thread_id);
      const view: ActivityView = b.done === undefined
        ? { thread_id: thread, running: false, verb: "", started: 0, elapsed_ms: 0, tokens: 0, queued: 0, tools: [], catch_up: null }
        : { thread_id: thread, running: true, verb: "Catching up", started: Date.now() - 5000, elapsed_ms: 5000, tokens: 0, queued: 0, tools: [], catch_up: { done: Number(b.done), total: Number(b.total) } };
      db.catchUp[thread] = view.running ? view : undefined;
      emit("activity", { type: "activity", ...view });
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/hold") {
      hooks.hold = b.on !== false;
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/sent") {
      const to = db.topics.find((t) => t.name === String(b.topic));
      if (!to) return json(res, 404, { error: "no topic" });
      const at = Date.now();
      const known = sent.find((d) => d.topic_id === to.id && d.message === String(b.message));
      if (known) Object.assign(known, { state: b.state, answer: b.answer ?? null, news: at });
      else sent.unshift({ topic_id: to.id, topic: to.name, thread_id: to.threads[0].id, event_id: sent.length + 1, message: String(b.message), sent_at: at, private: false, state: b.state as Dispatch["state"], answer: (b.answer as string) ?? null, seen: false, news: at });
      emit("topics", {});
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/note") {
      addEvent(Number(b.thread_id), "note", { text: String(b.text) }, "system");
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/route") {
      const chat = db.topics.find((t) => t.kind === "chat");
      if (!chat) return json(res, 409, { error: "open Chat first" });
      const to = db.topics.find((t) => t.name === String(b.topic ?? "camera"));
      if (!to) return json(res, 404, { error: "no topic" });
      const item: Item = {
        id: db.itemId++, kind: "route", text: `This goes to ${to.name}`, short: `sent to ${to.name}`, body: String(b.text ?? "import the new albums"),
        topic_id: chat.id, thread_id: chat.threads[0].id, blocking: false, created: Date.now(), state: "open",
        choices: [{ id: "send", label: `Send to ${to.name}` }, { id: "dismiss", label: "Not now" }], allow_other: false, sudo: false, topic_closed: false, selected: null,
        similar: typeof b.similar === "string" ? { topic_id: db.topics.find((t) => t.name === b.similar)?.id ?? 0, name: String(b.similar) } : null,
      };
      if (b.note) Object.assign(item, { what: "note", name: to.name, text: `For ${to.name}`, choices: [{ id: "send", label: `Note it in ${to.name}` }, { id: "dismiss", label: "Not now" }] });
      routeTargets.set(item.id, b.gone ? 0 : to.id);
      db.items.unshift(item);
      publish(item);
      return json(res, 200, { id: item.id });
    }
    if (path === "/dev/updates") {
      const at = updateConversation();
      db.updates = (b.cards as Partial<UpdatePrompt>[]).map((c) => ({ ...fakeCard(), ...c, thread_id: at }));
      const first = db.updates[0];
      const topicOf = db.topics.find((t) => t.name === "nier-update")!.id;
      const item: Item = {
        id: db.itemId++, kind: "decision", text: first.title, short: first.title, body: JSON.stringify({ id: first.id, verb: "update-prompt" }), topic_id: topicOf, thread_id: at, blocking: true, created: Date.now(), state: "open",
        choices: [{ id: "accept", label: "Accept" }, { id: "later", label: "Later" }, { id: "skip", label: "Skip" }], allow_other: false, sudo: false, topic_closed: false, selected: null,
      };
      first.item_id = item.id;
      db.items.unshift(item);
      publish(item);
      if (b.talk) {
        addEvent(at, "user_text", { text: "Update of Nier: Sort the old Later tasks (run 1)\nDo it.", delivery: "delivered", sent_text: "x" }, "user", { kind: "app" });
        addEvent(at, "assistant_text", { text: "I read the 14 tasks and what they came from. 6 are clearly over: I close them with the proof in each note." }, "assistant");
      }
      emit("topics", { type: "topics" });
      return json(res, 200, { thread_id: at });
    }
    if (path === "/dev/steal-held") {
      held = [];
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/disk") {
      Object.assign(diskState, b);
      emit("disk", { type: "disk", ...diskState });
      return json(res, 200, diskState);
    }
    if (path === "/dev/fail-delivery") {
      hooks.failDelivery = b.on !== false;
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/hold-reply") {
      hooks.holdReply = b.on !== false;
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/hold-read") {
      hooks.holdRead = b.on !== false;
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/not-delivered") {
      const list = db.events[Number(b.thread_id)] ?? [];
      const last = [...list].reverse().find((e) => e.kind === "user_text");
      if (last) setDelivery(Number(b.thread_id), last, "failed", "not delivered: the agent never read it");
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/fail-post") {
      hooks.failPost = b.on === false ? 0 : Number(b.status ?? 500);
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/hold-delivery") {
      hooks.holdDelivery = b.on !== false;
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/simulate") return json(res, 200, simulate(b.kind as string | undefined));
    if (path === "/dev/button") {
      const t = Number(b.thread_id);
      const f = findThread(t);
      if (f) f.thread.last_line = String(b.text);
      addEvent(t, "button", { verb: String(b.verb), text: String(b.text), data: null, blocking: false, ...(b.open ? { open: b.open } : {}) }, "assistant");
      emit("button", { type: "button", thread_id: t, verb: String(b.verb), text: String(b.text) });
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/threads") {
      const t = db.topics.find((x) => x.name === String(b.topic))!;
      const base = db.topics.flatMap((x) => x.threads).reduce((n, x) => Math.max(n, x.id), 0) + 1;
      const n = Number(b.n);
      for (let i = 0; i < n; i++) {
        const th = thread(base + i, t.id, `side thread ${i + 1}`, "active", "");
        t.threads.push(th);
        const list = (db.events[th.id] ??= []);
        list.push({ id: db.eventId++, thread_id: th.id, seq: 1, ts: Date.now() - (n - i) * 86400000, kind: "user_text", role: "user", body: { text: `work ${i + 1}` } });
      }
      emit("topics", { type: "topics" });
      return json(res, 200, { first: base });
    }
    if (path === "/dev/file") {
      const found = findThread(Number(b.thread_id));
      if (!found) return json(res, 404, { error: "no thread" });
      (db.files[found.topic.id] ??= []).push({ dir: "out", name: String(b.name), mtime: Date.now(), data: Buffer.from("made") });
      addEvent(found.thread.id, "tool_call", { id: `write-${b.name}`, name: "Write", input: { file_path: `out/${b.name}` } }, "assistant");
      addEvent(found.thread.id, "tool_result", { tool_use_id: `write-${b.name}`, content: "ok", is_error: false }, "tool");
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/assistant") {
      addEvent(Number(b.thread_id), "assistant_text", { text: String(b.text) }, "assistant");
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/reply") {
      const t = Number(b.thread_id);
      setWorker(t, "working");
      addEvent(t, "assistant_text", { text: String(b.text ?? "a reply") }, "assistant");
      setWorker(t, "warm");
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/worker") {
      setWorker(Number(b.thread_id), b.state as WorkerState);
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/worker-quiet") {
      db.workers[Number(b.thread_id)].state = b.state as WorkerState;
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/slots-quiet") {
      db.slots = b.slots as (number | null)[];
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/lagged") {
      emit("lagged", Number(b.skipped ?? 1));
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/drop-stream") {
      for (const c of clients) c.end();
      clients.clear();
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/start-turn") {
      startTurn();
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/meta") {
      const t = Number(b.thread_id ?? WORKING_THREAD);
      db.metaOver[t] = { ...db.metaOver[t], ...(b.meta as Partial<WorkerMeta>) };
      emitMeta(t);
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/tasks") {
      db.tasks = b.tasks as Db["tasks"];
      emit("tasks", { type: "tasks", thread_id: Number(b.thread_id ?? WORKING_THREAD), tasks: db.tasks });
      taskItems(Number(b.thread_id ?? WORKING_THREAD), db.tasks);
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/roadmap") {
      db.roadmap = { chapters: b.chapters as Db["roadmap"]["chapters"] };
      if (db.items.length) publish(db.items[db.items.length - 1]);
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/topic") {
      const t = db.topics.find((x) => x.id === Number(b.id));
      if (!t) return json(res, 404, { error: "no topic" });
      if (typeof b.state === "string") t.state = b.state as FTopic["state"];
      if (typeof b.name === "string") t.name = b.name;
      emit("topics", { type: "topics" });
      return json(res, 200, topicView(t));
    }
    if (path === "/dev/item") {
      const topic = db.topics.find((t) => t.id === Number(b.topic_id ?? 5));
      if (!topic) return json(res, 404, { error: "no topic" });
      const base = (b.item ?? {}) as Partial<Item>;
      const item: Item = {
        id: db.itemId++, kind: "permission", text: "Permission", short: "permission", topic_id: topic.id, thread_id: topic.threads[0].id, blocking: true, created: Date.now(), state: "open",
        choices: [{ id: "allow", label: "Allow" }, { id: "allow_always", label: "Allow always" }, { id: "deny", label: "Deny" }], allow_other: false, sudo: false, topic_closed: false, selected: null, ...base,
      };
      db.items.unshift(item);
      publish(item);
      emit("pending", { type: "pending", pending_id: item.id, thread_id: item.thread_id, kind: item.kind, open: true });
      return json(res, 200, { id: item.id });
    }
    if (path === "/dev/run-lines") {
      scriptLogs.set(Number(b.id), b.lines as string[]);
      if (b.exit) scriptExits.set(Number(b.id), Number(b.exit));
      else scriptExits.delete(Number(b.id));
      return json(res, 200, {});
    }
    if (path === "/dev/shell") {
      db.turn.bgInfo.push({ n: db.turn.n, at: db.turn.bgInfo.length + 20, arg: String(b.command ?? "sleep 600"), out: [] });
      emit("subagents", { type: "subagents", thread_id: WORKING_THREAD, agents: buildAgents() });
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/btw") {
      db.btwDelay = Number(b.ms ?? 300);
      return json(res, 200, { ok: true });
    }
    if (path === "/dev/state") return json(res, 200, { items: db.items, topics: db.topics, events: db.events, workers: db.workers, answers: db.answers });
    return json(res, 404, { error: "unknown dev route" });
  }

  const shown = /^\/preview\/([0-9a-f]+)$/.exec(path);
  if (shown && m === "GET") {
    const f = previews.get(shown[1]);
    previews.delete(shown[1]);
    if (!f || f.expires < Date.now()) return json(res, 404, { error: "not found" });
    res.writeHead(200, { "Content-Type": mime(f.name), "Content-Security-Policy": "sandbox allow-scripts", "Referrer-Policy": "no-referrer", "Cache-Control": "no-store" });
    return void res.end(f.data);
  }

  if (path === "/auth/phone" && m === "POST") return json(res, ...connectRoute(await body(req)));

  if (!path.startsWith("/api/")) return serveStatic(req, res);

  if (path === "/api/me" && m === "GET") return json(res, 200, me);
  const phones = phonesRoute(m, path);
  if (phones) return json(res, ...phones);
  if (/^\/api\/(hook-address|listeners\/|(topics|threads)\/\d+\/listeners)/.test(path)) {
    const sent = m === "PUT" || m === "POST" ? await body(req) : {};
    const answer = listenersRoute(m, url, sent, (thread) => db.topics.find((t) => t.threads.some((x) => x.id === thread))?.id);
    if (answer) {
      json(res, answer.code, answer.data);
      if (answer.topic !== undefined) emit("listeners", { type: "listeners", topic_id: answer.topic });
      return;
    }
  }
  if (path === "/api/options" && m === "GET") return json(res, ...readOptions());
  if ((r = /^\/api\/options\/([a-z-]+)$/.exec(path)) && m === "PUT") return json(res, ...saveFakeOption(r[1], await body(req)));
  if (path === "/api/rules" && m === "GET") return json(res, ...readRules());
  if (path === "/api/rules/repo" && m === "POST") return json(res, ...plugFakeRepo(await body(req)));
  if (path === "/api/rules/repo" && m === "DELETE") return json(res, ...unplugFakeRepo());
  if ((r = /^\/api\/rules\/([a-z0-9-]+)$/.exec(path)) && m === "PUT") return json(res, ...saveFakeRule(r[1], await body(req)));
  if (path === "/api/roadmap" && m === "GET") {
    const topic = url.searchParams.get("topic");
    return json(res, 200, { chapters: db.roadmap.chapters.filter((c) => topic === null || c.topic_id === Number(topic)) });
  }
  if (path === "/api/update" && m === "GET") return json(res, 200, update);
  if (path === "/api/update" && m === "POST") {
    if (!update.enabled) return json(res, 404, { error: "not found" });
    update.state = { state: "running", build: update.latest ?? "", step: "download", at: Date.now() };
    return json(res, 202, { started: true });
  }
  if (path === "/api/engines" && m === "GET") {
    const claude = ["resume", "fork", "compact", "background", "tasks", "forms", "statusline", "permission_hold", "permission_modes", "warming", "models", "effort", "session_id"];
    const choice = (id: string, label: string, group: string) => ({ id, label, group, provider: null });
    const models = [
      choice("opus", "Opus 5.6", "main"),
      choice("sonnet", "Sonnet 5.6", "main"),
      choice("haiku", "Haiku 5.5", "main"),
      choice("fable", "Fable 5.2", "main"),
      ...[["claude-opus-5-5", "Opus 5.5"], ["claude-opus-5", "Opus 5"], ["claude-opus-4-8", "Opus 4.8"], ["claude-sonnet-5-5", "Sonnet 5.5"], ["claude-sonnet-5", "Sonnet 5"], ["claude-sonnet-4-6", "Sonnet 4.6"], ["claude-haiku-4-5", "Haiku 4.5"], ["claude-fable-5-1", "Fable 5.1"]].map(([id, label]) => choice(id, label, "older")),
    ];
    const offered = (e: { name: string }) => ({ ...e, switched_off: unticked(e.name === "agy" ? "antigravity" : e.name) });
    return json(res, 200, [
      { name: "claude-code", label: "Claude Code", capabilities: claude, models, efforts: ["low", "medium", "high", "xhigh", "max"], default_model: "opus", default_effort: "medium", models_error: null },
      { name: "pi", label: "pi", capabilities: ["session_id", "models", "effort", "jump"], models: [{ id: "ccflare-codex/astra", label: "GPT Astra (gpt-6.2-astra)", group: "main", provider: "ccflare-codex" }, { id: "ccflare-codex/gpt-6.2-astra", label: "gpt-6.2-astra", group: "older", provider: "ccflare-codex" }], efforts: ["off", "minimal", "low", "medium", "high", "xhigh", "max"], default_model: null, default_effort: null, models_error: null },
      { name: "codex", label: "Codex", capabilities: ["session_id", "resume", "compact", "models", "effort"], models: [{ id: "astra", label: "GPT Astra (gpt-6.2-astra)", group: "main", provider: "ccflare-codex" }], efforts: ["low", "medium", "high", "xhigh", "max", "ultra"], default_model: null, default_effort: null, models_error: null },
      { name: "agy", label: "Antigravity", capabilities: ["session_id", "models"], models: [{ id: "gemini-pro", label: "Gemini Pro", group: "main", provider: null }], efforts: [], default_model: null, default_effort: null, models_error: null },
    ].map(offered));
  }
  if (path === "/api/health" && m === "GET") return json(res, diskState.full ? 503 : 200, { ok: !diskState.full, workers: 1, db: true, disk_full: diskState.full, disk_free: diskState.free_bytes, delivering: 0, build: "fake", api: 1, phase: "ready", pid: 1 });
  if (path === "/api/topics" && m === "GET") return json(res, 200, db.topics.map(topicView));
  if ((r = /^\/api\/threads\/(\d+)\/tasks$/.exec(path)) && m === "GET") {
    if (!findThread(Number(r[1]))) return json(res, 404, { error: "no such thread" });
    return json(res, 200, Number(r[1]) === WORKING_THREAD ? db.tasks : []);
  }
  if (path === "/api/workers" && m === "GET") {
    const out: Record<number, unknown> = {};
    for (const [id, w] of Object.entries(db.workers)) out[Number(id)] = { ...w, meta: metaFor(Number(id)), hold: hooks.hold, bg: w.state === "cold" || w.state === "dead" ? 0 : bgCount(Number(id)) };
    return json(res, 200, out);
  }
  if ((r = /^\/api\/threads\/(\d+)\/model$/.exec(path)) && m === "POST") {
    const found = findThread(Number(r[1]));
    if (!found) return json(res, 404, { error: "no such thread" });
    const t = found.thread;
    const b = await body(req);
    const efforts = ["low", "medium", "high", "xhigh", "max"];
    const models = ["opus", "sonnet", "haiku", "fable"];
    if (typeof b.effort === "string" && !efforts.includes(b.effort)) return json(res, 400, { error: `effort must be one of ${efforts.join(", ")}` });
    if (typeof b.model === "string" && !models.includes(b.model) && !/^claude-[a-z0-9-]+(\[1m\])?$/.test(b.model)) return json(res, 400, { error: "model is an alias or a full id" });
    if ("model" in b) t.model = (b.model as string | null) ?? null;
    if ("effort" in b) t.effort = (b.effort as string | null) ?? null;
    let applies = "now";
    if (db.workers[t.id]) {
      if (t.id === WORKING_THREAD && db.turn.running) {
        applies = "after_turn";
        db.metaPending.push(t.id);
      } else emitMeta(t.id);
    }
    return json(res, 200, { model: t.model ?? null, effort: t.effort ?? null, applies });
  }
  if (path === "/api/topics" && m === "POST") {
    const b = await body(req);
    if (hooks.delay > 0) await new Promise((ok) => setTimeout(ok, hooks.delay));
    if (b.engine !== undefined && !ENGINE_NAMES.includes(String(b.engine))) return json(res, 400, { error: `unknown engine ${String(b.engine)}` });
    if (b.parent_topic !== undefined) {
      const parent = db.topics.find((t) => t.id === b.parent_topic);
      if (!parent) return json(res, 404, { error: "not found" });
      if (parent.kind !== "area") return json(res, 400, { error: "threads are added to area topics only" });
      if (parent.threads.some((x) => x.title === b.name)) return json(res, 409, { error: "thread exists" });
      const made = thread(Math.max(0, ...db.topics.flatMap((t) => t.threads.map((x) => x.id))) + 1, parent.id, String(b.name), "active", "");
      made.engine = b.engine !== undefined ? String(b.engine) : (parent.default_engine ?? "claude-code");
      parent.threads.push(made);
      return json(res, 200, topicView(parent));
    }
    if (db.topics.some((t) => t.name === b.name)) return json(res, 409, { error: "exists" });
    const id = db.topics.length + 100;
    const t = topic(id, String(b.name), "active", [], String(b.kind ?? "task"));
    t.default_engine = b.engine !== undefined ? String(b.engine) : "claude-code";
    const first = thread(id + 1000, id, String(b.name), "active", "");
    first.engine = t.default_engine;
    t.threads.push(first);
    db.topics.push(t);
    return json(res, 200, topicView(t));
  }
  if ((r = /^\/api\/topics\/(\d+)\/engine$/.exec(path)) && m === "POST") {
    const t = db.topics.find((x) => x.id === Number(r![1]));
    if (!t) return json(res, 404, { error: "not found" });
    const b = await body(req);
    if (!ENGINE_NAMES.includes(String(b.engine))) return json(res, 400, { error: `unknown engine ${String(b.engine)}` });
    if (t.kind === "chat") return json(res, 409, { error: "the Chat topic has no engine choice" });
    t.default_engine = String(b.engine);
    return json(res, 200, { default_engine: t.default_engine });
  }
  if ((r = /^\/api\/threads\/(\d+)\/events$/.exec(path)) && m === "GET") {
    const id = Number(r[1]);
    if (!findThread(id)) return json(res, 404, { error: "no thread" });
    const before = url.searchParams.get("before_seq");
    const limit = Number(url.searchParams.get("limit") ?? 200);
    let list = db.events[id] ?? [];
    if (before) list = list.filter((e) => e.seq < Number(before));
    return json(res, 200, list.slice(-limit));
  }
  if ((r = /^\/api\/threads\/(\d+)\/messages$/.exec(path)) && m === "POST") {
    const id = Number(r[1]);
    const f = findThread(id);
    if (!f) return json(res, 404, { error: "no thread" });
    if (f.thread.state !== "active") return json(res, 409, { error: "thread done or paused" });
    if (diskState.full) return json(res, 507, { error: `disk full: ${Math.floor(diskState.free_bytes / 1048576)} MB free on ${diskState.path}` });
    const b = await body(req);
    const text = String(b.text ?? "");
    const slash = slashName(text);
    if (slash && FAKE_NIER_COMMANDS.some((c) => c[0] === slash)) return json(res, 400, { error: `/${slash} is a Nier command` });
    if (slash && FAKE_BLOCKED.includes(slash)) return json(res, 400, { error: `/${slash} is not available in Nier: it opens a Claude Code dialog Nier cannot show` });
    if (hooks.failPost) return json(res, hooks.failPost, { error: "the server could not store the message" });
    const seen = typeof b.client_id === "string" ? clientEvents.get(`${id}/${b.client_id}`) : undefined;
    if (seen !== undefined) return json(res, 200, { event_id: seen });
    const forms = db.items.filter((i) => !i.closed && isPending(i) && !i.no_wait && i.thread_id === id);
    for (const form of forms) closeItem(form, "overtaken by your message");
    const overtaken = forms.length ? { overtaken: forms.map((i) => i.id) } : {};
    const queued = id === WORKING_THREAD && db.turn.running;
    const shell = text.startsWith("!");
    if (!forms.length && hooks.hold && queued && !shell && b.now !== true) {
      const h = { id: heldId++, text, created: Date.now() };
      held.push(h);
      emit("held", { type: "held", thread_id: id, items: held });
      return json(res, 200, { held_id: h.id });
    }
    if (hooks.delay > 0) await new Promise((ok) => setTimeout(ok, hooks.delay));
    const ev = addEvent(id, "user_text", { text, queued, delivery: "queued" }, "user");
    if (typeof b.client_id === "string") clientEvents.set(`${id}/${b.client_id}`, ev.id);
    if (hooks.failDelivery) {
      failing.add(ev.id);
      later(150, () => setDelivery(id, ev, "failed", "the worker did not start"));
      return json(res, 200, { event_id: ev.id, ...overtaken });
    }
    if (hooks.holdDelivery) return json(res, 200, { event_id: ev.id, ...overtaken });
    later(100, () => delivered(id, ev));
    deliver(f.topic.id, outboxOf(f.topic.id).filter((i) => !i.blocking));
    if (!queued) reply(id, text);
    return json(res, 200, { event_id: ev.id, ...overtaken });
  }
  if ((r = /^\/api\/threads\/(\d+)\/held$/.exec(path)) && m === "GET") {
    return json(res, 200, Number(r[1]) === WORKING_THREAD ? held : []);
  }
  if ((r = /^\/api\/threads\/(\d+)\/held\/send$/.exec(path)) && m === "POST") {
    if (!held.length) return json(res, 409, { error: "nothing is queued" });
    return json(res, 200, { event_id: flushHeld(Number(r[1])) });
  }
  if ((r = /^\/api\/threads\/(\d+)\/held\/(\d+)$/.exec(path)) && m === "DELETE") {
    const i = held.findIndex((h) => h.id === Number(r![2]));
    if (i < 0) return json(res, 409, { error: "already sent" });
    const [h] = held.splice(i, 1);
    emit("held", { type: "held", thread_id: Number(r[1]), items: held });
    return json(res, 200, { text: h.text });
  }
  if ((r = /^\/api\/threads\/(\d+)\/messages\/(\d+)\/retry$/.exec(path)) && m === "POST") {
    const id = Number(r[1]);
    const ev = (db.events[id] ?? []).find((e) => e.id === Number(r![2]));
    if (!ev) return json(res, 404, { error: "no message" });
    if (diskState.full) return json(res, 507, { error: `disk full: ${Math.floor(diskState.free_bytes / 1048576)} MB free on ${diskState.path}` });
    const bd = ev.body as { text: string; delivery?: string };
    if (bd.delivery !== "failed") return json(res, 409, { error: "only a message that failed can be retried" });
    failing.delete(ev.id);
    setDelivery(id, ev, "queued");
    later(100, () => {
      if (hooks.failDelivery) return setDelivery(id, ev, "failed", "the worker did not start");
      delivered(id, ev);
      reply(id, bd.text);
    });
    return json(res, 200, { queued: true });
  }
  if ((r = /^\/api\/threads\/(\d+)\/messages\/(\d+)$/.exec(path)) && m === "DELETE") {
    const id = Number(r[1]);
    const list = db.events[id] ?? [];
    const i = list.findIndex((e) => e.id === Number(r![2]));
    if (i < 0) return json(res, 404, { error: "no message" });
    if ((list[i].body as { delivery?: string }).delivery !== "failed") return json(res, 409, { error: "only a message that failed can be withdrawn" });
    list.splice(i, 1);
    return json(res, 200, { withdrawn: true });
  }
  if ((r = /^\/api\/threads\/(\d+)\/(pause|resume|done)$/.exec(path)) && m === "POST") {
    const id = Number(r[1]);
    const f = findThread(id);
    if (!f) return json(res, 404, { error: "no thread" });
    f.thread.state = r[2] === "pause" ? "paused" : r[2] === "done" ? "done" : "active";
    f.topic.state = f.topic.threads.every((t) => t.state === "done") ? "done" : "active";
    const row: ThreadRow = { id: f.thread.id, topic_id: f.thread.topic_id, parent_thread_id: f.thread.parent, title: f.thread.title, state: f.thread.state, depth: f.thread.depth, created: 0, engine: f.thread.engine };
    return json(res, 200, row);
  }
  if (path === "/api/update-prompts" && m === "GET") return json(res, 200, db.updates);
  if ((r = /^\/api\/update-prompts\/([\w-]+)\/(rows|answer|changes|undo)$/.exec(path))) {
    const card = db.updates.find((u) => u.id === r![1]);
    if (!card) return json(res, 404, { error: "not found" });
    if (r[2] === "rows") return json(res, 200, FAKE_ROWS.map((label, id) => ({ subject: "item", id, label })));
    if (r[2] === "changes") return json(res, 200, FAKE_CHANGES.map((summary, applied_id) => ({ applied_id, summary, undone: false })));
    const b = await body(req);
    if (r[2] === "undo") {
      const out = fakeUndo(card, b.dry_run !== false);
      if (!out.dry_run) emit("topics", { type: "topics" });
      return json(res, 200, out);
    }
    fakeAnswer(card, String(b.choice), typeof b.words === "string" ? b.words : null);
    emit("topics", { type: "topics" });
    return json(res, 200, card);
  }
  if (path === "/api/items/closed" && m === "GET") {
    const topic = url.searchParams.get("topic");
    return json(res, 200, db.ended.filter((i) => !topic || i.topic_id === Number(topic)));
  }
  if (path === "/api/items" && m === "GET") {
    const all = url.searchParams.get("all") === "true";
    const topic = url.searchParams.get("topic");
    const blocking = url.searchParams.get("blocking");
    return json(res, 200, db.items.filter((i) => (all || i.state !== "closed") && (!topic || i.topic_id === Number(topic)) && (blocking === null || i.blocking === (blocking === "true"))));
  }
  if (path === "/api/reader/repos" && m === "GET") return json(res, 200, READER_REPOS);
  if ((r = /^\/api\/reader\/([^/]+)\/(index|page|search|log|refresh)$/.exec(path))) {
    const repo = decodeURIComponent(r[1]);
    if (!READER_INDEX[repo]) return json(res, 404, { error: "not found" });
    const packages = READER_REPOS.find((x) => x.name === repo)?.kind === "packages";
    if (r[2] === "index" && m === "GET") return json(res, 200, READER_INDEX[repo]);
    if (r[2] === "log" && m === "GET") return json(res, 200, packages ? [] : [{ hash: "abc1234", subject: `docs: update ${repo}`, date: Date.now() - 3600_000 }]);
    if (r[2] === "refresh" && m === "POST") return json(res, 200, { ok: true, outcome: packages ? "packages are read from disk on every request; nothing to pull" : "Already up to date." });
    if (r[2] === "page" && m === "GET") {
      const p = url.searchParams.get("path") ?? "";
      if (p.split("/").some((x) => x === ".." || x.startsWith("."))) return json(res, 400, { error: "path is outside the repository or hidden" });
      const text = READER_PAGES[repo]?.[p];
      if (text === undefined) return json(res, 404, { error: "not found" });
      const f = READER_FRONT[`${repo}/${p}`];
      const front = f && (f.name || f.summary) ? { name: f.name || null, summary: f.summary || null, status: null } : null;
      return json(res, 200, { repo, path: p, title: f?.title ?? p, front, text, size: text.length, mtime: 0 });
    }
    if (r[2] === "search" && m === "GET") {
      const q = (url.searchParams.get("q") ?? "").toLowerCase();
      if (q.length < 2) return json(res, 200, []);
      const hits = Object.entries(READER_PAGES[repo] ?? {})
        .filter(([p, t]) => p.toLowerCase().includes(q) || t.toLowerCase().includes(q))
        .map(([p, t]) => ({ path: p, title: READER_FRONT[`${repo}/${p}`]?.title ?? p, snippet: t.toLowerCase().includes(q) ? t.slice(0, 60) : null, score: 1 }));
      const labels = packages
        ? READER_INDEX[repo].sections
            .flatMap((sec) => sec.entries)
            .filter((e) => e.title.toLowerCase().includes(q) || (e.summary ?? "").toLowerCase().includes(q))
            .map((e) => ({ path: e.path, title: e.title, snippet: e.summary ?? null, score: 20 }))
        : [];
      return json(res, 200, [...labels, ...hits.filter((h) => !labels.some((l) => l.path === h.path))]);
    }
  }
  if (path === "/api/chat/sent" && m === "GET") {
    const visit = (id: number) => Math.max(0, ...(db.topics.find((t) => t.id === id)?.threads.map((t) => t.read_at ?? 0) ?? []));
    return json(res, 200, sent.map(({ news, ...d }) => ({ ...d, seen: visit(d.topic_id) >= news })));
  }
  if (path === "/api/chat" && m === "GET") {
    const chat = db.topics.find((t) => t.kind === "chat");
    if (!chat) return json(res, 404, { error: "Chat not created yet" });
    return json(res, 200, { topic_id: chat.id, thread_id: chat.threads[0].id });
  }
  if ((r = /^\/api\/items\/(\d+)\/preview$/.exec(path)) && m === "GET") {
    const item = db.items.find((i) => i.id === Number(r![1]));
    if (!item) return json(res, 404, { error: "no item" });
    if (item.kind !== "proposal") return json(res, 400, { error: "not a proposal" });
    return json(res, 200, { summary: `creates the thread "${proposalName(item)}" in ${findTopicName(item.topic_id)}` });
  }
  if ((r = /^\/api\/topics\/(\d+)\/split$/.exec(path)) && m === "POST") {
    const from = db.topics.find((t) => t.id === Number(r![1]));
    if (!from) return json(res, 404, { error: "no topic" });
    const b = await body(req);
    const part = (Array.isArray(b.parts) ? b.parts[0] : null) as { name?: string; threads?: number[] } | null;
    const name = String(part?.name ?? "").trim();
    if (!name) return json(res, 400, { error: "name must be 1 to 100 characters" });
    if (db.topics.some((t) => t.name === name)) return json(res, 409, { error: `a topic named ${name} exists` });
    const moving = from.threads.filter((x) => part?.threads?.includes(x.id));
    const summary = `creates the topic ${name}; ${moving.length} thread(s) moved`;
    if (b.dry_run !== false) return json(res, 200, { id: null, dry_run: true, summary, plan: [`create the task topic ${name}`, ...moving.map((x) => `move the thread ${x.title} into ${name}`)], topics: [] });
    const nid = db.topics.reduce((n, t) => Math.max(n, t.id), 0) + 1;
    const fresh = moving.length ? [] : [thread(db.topics.flatMap((t) => t.threads).reduce((n, x) => Math.max(n, x.id), 0) + 1, nid, name, "active", "")];
    from.threads = from.threads.filter((x) => !moving.includes(x));
    moving.forEach((x) => (x.topic_id = nid));
    const made = topic(nid, name, "active", [...moving, ...fresh], "task");
    db.topics.push(made);
    const id = db.applied.reduce((n, a) => Math.max(n, a.id), 0) + 1;
    db.applied.push({ id, action: "split", actor: "user", applied: Date.now(), summary: `created the topic ${name}`, target: name, topic: from.name, topic_id: from.id });
    undoers.set(id, () => {
      db.topics = db.topics.filter((t) => t !== made);
      moving.forEach((x) => (x.topic_id = from.id));
      from.threads.push(...moving);
    });
    return json(res, 200, { id, dry_run: false, summary: `created the topic ${name}`, plan: [], topics: [{ topic_id: nid, name, thread_id: made.threads[0].id }] });
  }
  if ((r = /^\/api\/threads\/(\d+)\/rename$/.exec(path)) && m === "POST") {
    const f = findThread(Number(r[1]));
    if (!f) return json(res, 404, { error: "no thread" });
    const b = await body(req);
    const title = String(b.title ?? "").trim();
    if (!title || title.length > 100 || title.includes("/")) return json(res, 400, { error: "name must be 1 to 100 characters without slash or newline" });
    if (f.topic.threads.some((x) => x.id !== f.thread.id && x.title === title)) return json(res, 409, { error: `${f.topic.name} already has a thread ${title}` });
    const old = f.thread.title;
    const summary = `thread ${old} renamed to ${title}`;
    if (title === old) return json(res, 200, { id: null, dry_run: b.dry_run !== false, changed: false, action: "rename_thread", topic_id: f.topic.id, summary: `the thread is already named ${title}`, plan: [] });
    if (b.dry_run !== false) return json(res, 200, { id: null, dry_run: true, changed: true, action: "rename_thread", topic_id: f.topic.id, summary, plan: [summary] });
    f.thread.title = title;
    const id = db.applied.reduce((n, a) => Math.max(n, a.id), 0) + 1;
    db.applied.push({ id, action: "rename_thread", actor: "user", applied: Date.now(), summary, target: title, topic: f.topic.name, topic_id: f.topic.id });
    const thr = f.thread;
    undoers.set(id, () => {
      thr.title = old;
    });
    return json(res, 200, { id, dry_run: false, changed: true, action: "rename_thread", topic_id: f.topic.id, summary, plan: [summary] });
  }
  if ((r = /^\/api\/threads\/(\d+)\/(archive|unarchive)$/.exec(path)) && m === "POST") {
    const f = findThread(Number(r[1]));
    if (!f) return json(res, 404, { error: "no thread" });
    const b = await body(req);
    const archived = r[2] === "archive";
    const action = `${r[2]}_thread`;
    if (!!f.thread.archived === archived) return json(res, 200, { id: null, dry_run: b.dry_run !== false, changed: false, action, topic_id: f.topic.id, summary: `the thread ${f.thread.title} is already ${archived ? "archived" : "not archived"}`, plan: [] });
    if (archived && db.workers[f.thread.id]?.state === "working") return json(res, 409, { error: `the thread ${f.thread.title} has a running session; try again when it is idle` });
    const summary = `thread ${f.thread.title} ${archived ? "archived" : "unarchived"}`;
    if (b.dry_run !== false) return json(res, 200, { id: null, dry_run: true, changed: true, action, topic_id: f.topic.id, summary, plan: [summary] });
    f.thread.archived = archived;
    const id = db.applied.reduce((n, a) => Math.max(n, a.id), 0) + 1;
    db.applied.push({ id, action, actor: "user", applied: Date.now(), summary, target: f.thread.title, topic: f.topic.name, topic_id: f.topic.id });
    const thr = f.thread;
    undoers.set(id, () => {
      thr.archived = !archived;
    });
    return json(res, 200, { id, dry_run: false, changed: true, action, topic_id: f.topic.id, summary, plan: [summary] });
  }
  if ((r = /^\/api\/threads\/(\d+)\/move$/.exec(path)) && m === "POST") {
    const f = findThread(Number(r[1]));
    if (!f) return json(res, 404, { error: "no thread" });
    const b = await body(req);
    const to = db.topics.find((t) => t.id === Number(b.topic_id));
    if (!to) return json(res, 404, { error: "no topic" });
    if (to.id === f.topic.id) return json(res, 409, { error: "the thread is already in that topic" });
    if (f.topic.threads.length < 2) return json(res, 409, { error: "move the topic instead (merge)" });
    if (workingThreadId(f.thread.id)) return json(res, 409, { error: "the thread is working" });
    const summary = `move ${f.thread.title} from ${f.topic.name} to ${to.name}`;
    if (b.dry_run !== false) return json(res, 200, { id: null, dry_run: true, changed: false, action: "move_thread", topic_id: to.id, summary, plan: [summary, "the worker restarts in the new topic folder"] });
    const from = f.topic;
    from.threads = from.threads.filter((x) => x.id !== f.thread.id);
    f.thread.topic_id = to.id;
    to.threads.push(f.thread);
    const id = db.applied.reduce((n, a) => Math.max(n, a.id), 0) + 1;
    db.applied.push({ id, action: "move_thread", actor: "user", applied: Date.now(), summary, target: to.name, topic: from.name, topic_id: to.id });
    const thr = f.thread;
    undoers.set(id, () => {
      to.threads = to.threads.filter((x) => x.id !== thr.id);
      thr.topic_id = from.id;
      from.threads.push(thr);
    });
    return json(res, 200, { id, dry_run: false, changed: true, action: "move_thread", topic_id: to.id, summary, plan: [summary] });
  }
  if ((r = /^\/api\/items\/(\d+)\/answer$/.exec(path)) && m === "POST") {
    const item = db.items.find((i) => i.id === Number(r![1]));
    if (!item) return json(res, 404, { error: "no item" });
    if (item.state !== "open") return json(res, 409, { error: "item is not open; undo it first" });
    const b = await body(req);
    const choice = typeof b.choice === "string" ? b.choice : null;
    const note = typeof b.note === "string" ? b.note : null;
    const also = typeof b.also === "string" ? b.also : undefined;
    if (isPending(item)) {
      if (item.kind === "permission" && !["allow", "allow_always", "deny", "accept_edits", "manual", "keep_planning"].includes(choice ?? "")) return json(res, 400, { error: "choice must be allow, allow_always or deny (a plan: accept_edits, manual or keep_planning)" });
      const hasAnswers = typeof b.answers === "object" && b.answers !== null;
      if (item.kind === "question" && !choice && !note && !hasAnswers) return json(res, 400, { error: "choice, note or answers is required for a question" });
      item.selected = { choice, note };
      db.answers.push({ id: item.id, choice, note, has_answers: hasAnswers, also });
      if (item.kind === "permission" && choice === "allow_always") (db.rules[item.topic_id] ??= []).push({ id: db.ruleId++, rule: `Bash(${(item.cmd ?? "").split(" ").slice(0, 2).join(" ")}:*)` });
      const given = hasAnswers ? Object.values(b.answers as Record<string, string>) : [];
      const said = given.length && note ? [...given, `Also: ${note}`].join("; ") : (note ?? labelOf(item, choice));
      const line = item.kind === "permission" ? `${labelOf(item, choice).toLowerCase()}: ${item.short}` : `answered: ${said}`;
      closeItem(item, line);
      agentReact(item, choice ?? "", note);
      return json(res, 200, item);
    }
    if (item.kind === "route") {
      if (choice === "dismiss") {
        closeItem(item, "not sent");
        return json(res, 200, item);
      }
      const target = db.topics.find((t) => t.id === (typeof b.topic_id === "number" ? b.topic_id : routeTargets.get(item.id)));
      if (!target) return json(res, 409, { error: "topic is gone" });
      if (item.what === "note") {
        addEvent(item.thread_id, "notice", { text: `Note kept for ${target.name}: it reads it with its next message.` }, "system");
        item.result = { summary: `noted for ${target.name}`, name: target.name, topic_id: target.id, thread_id: null, created: false };
        closeItem(item, `noted for ${target.name}`);
        return json(res, 200, item);
      }
      const dest = target.threads[0];
      const text = typeof b.text === "string" ? b.text : (item.body ?? "");
      addEvent(dest.id, "user_text", { text, shell: false, queued: false, delivery: "delivered", sent_text: `<nier-app>Sent by the Nier app, not typed by the person.</nier-app>\n${text}` }, "user", { kind: "app" });
      reply(dest.id, text);
      item.result = { summary: `sent to ${target.name}`, name: target.name, topic_id: target.id, thread_id: dest.id, created: false };
      closeItem(item, `sent to ${target.name}`);
      return json(res, 200, item);
    }
    if (item.kind === "proposal" && choice === "accept") {
      const f = findThread(item.thread_id);
      const name = proposalName(item);
      const nt = f ? db.topics.find((t) => t.id === f.topic.id) : undefined;
      if (!nt) return json(res, 409, { error: "topic is gone" });
      const newThread = thread(db.topics.flatMap((t) => t.threads).reduce((n, x) => Math.max(n, x.id), 0) + 1, nt.id, name, "active", "");
      nt.threads.push(newThread);
      item.result = { summary: `created the thread ${name}`, name, topic_id: nt.id, thread_id: newThread.id, created: true };
      closeItem(item, `applied: created the thread ${name}`);
      return json(res, 200, item);
    }
    if (!choice && !note) return json(res, 400, { error: "choice or note is required" });
    if (choice && item.choices?.length && !item.allow_other && !item.choices.some((c) => c.id === choice)) return json(res, 400, { error: "choice is not one of the offered ones" });
    item.state = "selected";
    item.selected = { choice, note };
    if (item.blocking) {
      deliver(item.topic_id, [item], also);
    } else publish(item);
    return json(res, 200, item);
  }
  if ((r = /^\/api\/items\/(\d+)\/undo$/.exec(path)) && m === "POST") {
    const item = db.items.find((i) => i.id === Number(r![1]));
    if (!item) return json(res, 404, { error: "no item" });
    if (item.state !== "selected") return json(res, 409, { error: "item was already sent or is not selected" });
    item.state = "open";
    item.selected = null;
    publish(item);
    return json(res, 200, item);
  }
  if ((r = /^\/api\/items\/(\d+)\/dismiss$/.exec(path)) && m === "POST") {
    const item = db.items.find((i) => i.id === Number(r![1]));
    if (!item) return json(res, 404, { error: "no item" });
    if (isPending(item)) return json(res, 409, { error: "a worker waits for this item; answer it" });
    if (item.state === "closed") return json(res, 409, { error: "item is already closed" });
    closeItem(item, `${item.short}: dismissed`, false, [], "person", "dismissed");
    return json(res, 200, item);
  }
  if ((r = /^\/api\/items\/(\d+)\/run$/.exec(path)) && m === "POST") {
    const item = db.items.find((i) => i.id === Number(r![1]));
    if (!item) return json(res, 404, { error: "no item" });
    if (item.kind !== "script") return json(res, 400, { error: "only script items can run" });
    const again = item.state === "closed" && item.run?.state === "failed";
    if (!again && (item.state !== "open" || item.run)) return json(res, 409, { error: "script already ran or is running" });
    if (item.sudo) return json(res, 409, { error: "no polkit authentication agent runs in this session" });
    const log = scriptLogs.get(item.id) ?? ["exit 0"];
    const exit = scriptExits.get(item.id) ?? 0;
    item.state = "open";
    item.closed = null;
    db.ended = db.ended.filter((e) => e.id !== item.id);
    item.run = { state: "running", lines: [] };
    let i = 0;
    const step = () => {
      if (i < log.length) {
        item.run!.lines.push(log[i++]);
        publish(item);
        later(300, step);
      } else if (exit) {
        const line = `${item.name}: failed (note: ${again ? "run again; " : ""}exit ${exit})`;
        item.run = { state: "failed", exit_code: exit, lines: log };
        addEvent(item.thread_id, "results", { text: line, items: [{ id: item.id, line, script_failed: true, sudo: item.sudo }] }, "system");
        closeItem(item, line, true, log);
      } else {
        item.run = { state: "done", exit_code: 0, lines: log };
        closeItem(item, `ran ${item.name}, log ${log.length} lines`, false, log);
      }
    };
    later(150, step);
    publish(item);
    return json(res, 200, item);
  }
  if ((r = /^\/api\/topics\/(\d+)\/outbox$/.exec(path)) && m === "GET") return json(res, 200, outboxOf(Number(r[1])));
  if ((r = /^\/api\/topics\/(\d+)\/items\/send$/.exec(path)) && m === "POST") {
    const topicId = Number(r[1]);
    return json(res, 200, { sent: deliver(topicId, outboxOf(topicId)) });
  }
  if ((r = /^\/api\/topics\/(\d+)\/kind$/.exec(path)) && m === "POST") {
    const t = db.topics.find((x) => x.id === Number(r![1]));
    if (!t) return json(res, 404, { error: "not found" });
    const b = await body(req);
    if (b.kind !== "area" && b.kind !== "task") return json(res, 400, { error: "kind must be area or task" });
    const changed = t.kind !== b.kind;
    t.kind = b.kind;
    emit("topics", { type: "topics" });
    return json(res, 200, { id: null, dry_run: false, changed, action: "kind", topic_id: t.id, summary: `kind set to ${b.kind}`, plan: [] });
  }
  if ((r = /^\/api\/topics\/(\d+)\/(archive|unarchive)$/.exec(path)) && m === "POST") {
    const t = db.topics.find((x) => x.id === Number(r![1]));
    if (!t) return json(res, 404, { error: "no topic" });
    t.state = r[2] === "archive" ? "archived" : "active";
    emit("topics", { type: "topics" });
    return json(res, 200, topicView(t));
  }
  if (path === "/api/slots" && m === "GET") return json(res, 200, { slots: db.slots, pinned: db.pinned });
  if (path === "/api/slots" && m === "PUT") {
    const b = await body(req);
    const next = (b.slots as (number | null)[]).slice(0, 20);
    while (next.length < 20) next.push(null);
    if (next.some((x, i) => db.pinned[i] && x !== db.slots[i])) return json(res, 409, { error: "a pinned slot would change" });
    db.slots = next;
    emit("slots", { type: "slots", slots: db.slots, pinned: db.pinned });
    return json(res, 200, { slots: db.slots, pinned: db.pinned });
  }
  if ((r = /^\/api\/slots\/(\d+)\/pin$/.exec(path)) && m === "POST") {
    const n = Number(r[1]) - 1;
    const b = await body(req);
    if (n < 0 || n > 19 || (b.pinned && db.slots[n] === null)) return json(res, 404, { error: "no slot" });
    db.pinned[n] = !!b.pinned;
    emit("slots", { type: "slots", slots: db.slots, pinned: db.pinned });
    return json(res, 200, { slots: db.slots, pinned: db.pinned });
  }
  if (path === "/api/sort/proposals" && m === "GET") {
    const st = url.searchParams.get("state");
    return json(res, 200, db.proposals.filter((p) => !st || p.state === st));
  }
  if (path === "/api/sort/propose" && m === "POST") return json(res, 200, { id: 2, state: "running" });
  if (path === "/api/sort/sessions/propose" && m === "POST") {
    if (!db.proposals.some((p) => p.subject === "session_group" && p.state === "pending")) return json(res, 400, { error: "no unsorted sessions" });
    return json(res, 200, { id: 2, state: "done", folders: 4, created: Date.now(), kind: "sessions" });
  }
  if (path === "/api/sort/accept-all" && m === "POST") {
    const b = await body(req);
    const dry = b.dry_run !== false;
    const runId = typeof b.run_id === "number" ? b.run_id : null;
    const lines: AcceptAllLine[] = [];
    for (const p of db.proposals.filter((x) => x.state === "pending" && (runId === null || x.run_id === runId))) {
      const bad = validateProposal(p);
      const target = p.target ?? null;
      if (bad) lines.push({ proposal_id: p.id, action: p.action, target, result: `failed: ${bad}` });
      else if (dry) lines.push({ proposal_id: p.id, action: p.action, target, result: `would apply: ${describeProposal(p)}` });
      else {
        applyProposal(p);
        lines.push({ proposal_id: p.id, action: p.action, target, result: `applied: ${describeProposal(p)}` });
      }
    }
    return json(res, 200, lines);
  }
  if (path === "/api/sort/applied" && m === "GET") return json(res, 200, db.applied.slice().sort((a, b) => b.applied - a.applied).slice(0, Number(url.searchParams.get("limit") ?? 100)));
  if ((r = /^\/api\/sort\/applied\/(\d+)\/undo$/.exec(path)) && m === "POST") {
    const id = Number(r[1]);
    const a = db.applied.find((x) => x.id === id);
    if (!a) return json(res, 404, { error: "no such change" });
    if (a.undone) return json(res, 409, { error: "already undone" });
    const b = await body(req);
    const dry = b.dry_run !== false;
    if (!dry) {
      undoers.get(id)?.();
      a.undone = Date.now();
      emit("topics", { type: "topics" });
    }
    return json(res, 200, { applied_id: id, dry_run: dry, undone: !dry, changes: [`undo: ${a.summary}`], ...(dry ? { hint: "nothing changed yet; send dry_run false to undo" } : {}) });
  }
  if (path === "/api/agent-writes" && m === "GET") return json(res, 200, db.writes.slice().sort((a, b) => b.ts - a.ts).slice(0, Number(url.searchParams.get("limit") ?? 100)));
  if ((r = /^\/api\/sort\/proposals\/(\d+)\/(accept|refuse)$/.exec(path)) && m === "POST") {
    const p = db.proposals.find((x) => x.id === Number(r![1]));
    if (!p) return json(res, 404, { error: "no proposal" });
    if (p.state !== "pending") return json(res, 409, { error: "already decided" });
    const b = r[2] === "accept" ? await body(req) : {};
    if (r[2] === "refuse") {
      p.state = "refused";
      return json(res, 200, p);
    }
    const group = p.subject === "session_group";
    if (typeof b.action === "string") {
      if (group !== ["attach_session", "new_topic", "cull"].includes(b.action)) return json(res, 400, { error: `action ${b.action} does not fit this proposal` });
      p.action = b.action;
    }
    if (b.target !== undefined) p.target = b.target as string | null;
    const bad = validateProposal(p);
    if (bad) return json(res, bad.startsWith("no topic") || bad.startsWith("topic name taken") ? 409 : 400, { error: bad });
    applyProposal(p);
    return json(res, 200, p);
  }
  if (path === "/api/usage") return json(res, 200, usageView());
  if (path === "/api/accounts/threads") return json(res, 200, db.usageCase ? caseThreads(db.usageCase) : []);
  if (path === "/api/plan-prices") return json(res, 200, fakePlanPrices);
  if (path.startsWith("/api/plan-prices/") && m === "PUT") {
    const b = await body(req);
    return json(res, 200, saveFakePlanPrice(path.split("/")[3], b.price as number | null, String(b.currency)));
  }
  if (path === "/api/stats") return json(res, 200, { model: "stats", page: db.usageModel === "pool" ? poolView() : db.usageModel === "tokens" ? tokenPage(Date.now()) : db.usageModel === "sign_in" || db.usageModel === "api_key" ? plainPage(Date.now()) : accountPage(Date.now(), db.statsAccounts) });
  if (path === "/api/search") {
    const q = (url.searchParams.get("q") ?? "").toLowerCase();
    const hits = Object.values(db.events).flat().filter((e) => e.kind === "user_text" && String((e.body as { text: string }).text).toLowerCase().includes(q)).map((e) => ({ thread_id: e.thread_id, seq: e.seq, snippet: (e.body as { text: string }).text }));
    return json(res, 200, hits);
  }
  if (path === "/api/search/all") {
    const words = (url.searchParams.get("q") ?? "").toLowerCase().split(/\s+/).filter(Boolean);
    const limit = Number(url.searchParams.get("limit") ?? 20);
    if (words.join(" ").length < 2) return json(res, 200, []);
    const has = (text: string) => words.every((w) => text.toLowerCase().includes(w));
    const place = (thread: number) => {
      const f = findThread(thread)!;
      return { topic_id: f.topic.id, topic_name: f.topic.name, thread_id: thread, thread_title: f.thread.title, archived: !!f.thread.archived };
    };
    const textOf = (e: RawEvent) => String((e.body as { text?: string }).text ?? "");
    const searchable = (e: RawEvent) => (e.kind === "user_text" || e.kind === "assistant_text") && has(textOf(e));
    const topicHits = db.topics.filter((t) => has(`${t.name} ${t.goal ?? ""}`)).map((t) => ({ kind: "topic", topic_id: t.id, topic_name: t.name, thread_id: null, thread_title: null, event_id: null, seq: null, transcript_id: null, ts: t.last_activity, snippet: t.goal || t.name, archived: t.state === "archived" }));
    const sessions = Object.entries(db.history).flatMap(([thread, list]) => list.map((h) => ({ thread: Number(thread), h })));
    const sessionHits = sessions.filter(({ h }) => has(h.title ?? "")).map(({ thread, h }) => ({ kind: "session", ...place(thread), event_id: null, seq: null, transcript_id: h.transcript_id, ts: h.started, snippet: h.title ?? "" }));
    const live = Object.entries(db.events).flatMap(([thread, list]) => list.filter(searchable).map((e) => ({ kind: "message", ...place(Number(thread)), event_id: e.id, seq: e.seq, transcript_id: null, ts: e.ts, snippet: textOf(e) })));
    const old = sessions.flatMap(({ thread, h }) => (db.transcripts[h.transcript_id] ?? []).filter(searchable).map((e) => ({ kind: "message", ...place(thread), event_id: e.id, seq: e.seq, transcript_id: h.transcript_id, ts: e.ts, snippet: textOf(e) })));
    return json(res, 200, [...topicHits, ...sessionHits, ...live, ...old].slice(0, limit));
  }
  if ((r = /^\/api\/threads\/(\d+)\/activity$/.exec(path))) {
    if (!findThread(Number(r[1]))) return json(res, 404, { error: "no thread" });
    return json(res, 200, db.catchUp[Number(r[1])] ?? (Number(r[1]) === WORKING_THREAD && db.turn.running ? buildActivity() : null));
  }
  if ((r = /^\/api\/threads\/(\d+)\/subagents$/.exec(path))) {
    return json(res, 200, Number(r[1]) === WORKING_THREAD ? (db.runs ?? (db.nested ? nestedAgents() : buildAgents())) : bgAgents(Number(r[1])));
  }
  if ((r = /^\/api\/topics\/(\d+)\/permissions$/.exec(path)) && m === "GET") {
    const t = db.topics.find((x) => x.id === Number(r![1]));
    if (!t) return json(res, 404, { error: "no such topic" });
    return json(res, 200, { mode: t.perm_mode, rules: db.rules[t.id] ?? [] });
  }
  if ((r = /^\/api\/topics\/(\d+)\/permissions\/(\d+)$/.exec(path)) && m === "DELETE") {
    const list = db.rules[Number(r[1])] ?? [];
    if (!list.some((x) => x.id === Number(r![2]))) return json(res, 404, { error: "no such rule" });
    db.rules[Number(r[1])] = list.filter((x) => x.id !== Number(r![2]));
    return json(res, 200, { removed: true, applies: "now" });
  }
  if ((r = /^\/api\/threads\/(\d+)\/btw$/.exec(path)) && m === "POST") {
    const b = await body(req);
    const q = String(b.question ?? "");
    if (!findThread(Number(r[1]))) return json(res, 404, { error: "no such thread" });
    if (q === "fail") return json(res, 409, { error: "no session yet" });
    await new Promise((ok) => setTimeout(ok, db.btwDelay));
    return json(res, 200, { answer: `Teal. (side answer to: ${q})` });
  }
  if ((r = /^\/api\/subagents\/([^/]+)\/transcript$/.exec(path))) return json(res, 200, r[1].includes("-run") ? runSteps() : transcriptOf(decodeURIComponent(r[1])));
  if ((r = /^\/api\/subagents\/([^/]+)\/stop$/.exec(path)) && m === "POST") {
    const run = db.runs?.find((x) => x.id === decodeURIComponent(r![1]));
    if (!run?.can_stop) return json(res, 409, { error: "this sub-agent is already over" });
    Object.assign(run, { state: "stopped", can_stop: false, ended: Date.now(), reason: null });
    emit("subagents", { type: "subagents", thread_id: WORKING_THREAD, agents: db.runs });
    res.writeHead(204).end();
    return;
  }
  if ((r = /^\/api\/topics\/(\d+)$/.exec(path)) && m === "PATCH") {
    const t = db.topics.find((x) => x.id === Number(r![1]));
    if (!t) return json(res, 404, { error: "no topic" });
    const b = await body(req);
    if (typeof b.goal === "string" && b.goal.length > 300) return json(res, 400, { error: "goal over 300 chars" });
    if (typeof b.notes === "string" && Buffer.byteLength(b.notes) > 20480) return json(res, 400, { error: "notes over 20 KB" });
    if (typeof b.doc_page === "string" && !/^[\w.-]+\/topics\/.+\.md$/.test(b.doc_page)) return json(res, 400, { error: "doc_page must be <repo>/topics/...md" });
    if ("goal" in b) t.goal = (b.goal as string | null) ?? "";
    if ("notes" in b) t.notes = (b.notes as string | null) ?? "";
    if ("doc_page" in b) t.doc_page = (b.doc_page as string | null) ?? "";
    return json(res, 200, topicView(t));
  }
  if ((r = /^\/api\/topics\/(\d+)\/folder$/.exec(path)) && m === "GET") {
    const id = Number(r[1]);
    if (!db.topics.some((t) => t.id === id)) return json(res, 404, { error: "no topic" });
    const dir = url.searchParams.get("dir") ?? "";
    if (!["in", "out", "pending", "work", "scratch-out", "outputs"].includes(dir)) return json(res, 400, { error: "bad dir" });
    const want = dir === "outputs" ? ["out", "scratch-out"] : [dir];
    const list = (db.files[id] ?? []).filter((f) => want.includes(f.dir)).map((f) => ({ path: `${f.dir}/${f.name}`, size: f.data.length, mtime: f.mtime, dir: f.dir, backed_up: !SCRATCH.includes(f.dir) }));
    return json(res, 200, list.sort((a, b) => b.mtime - a.mtime));
  }
  if ((r = /^\/api\/topics\/(\d+)\/folder\/raw$/.exec(path)) && m === "GET") {
    const id = Number(r[1]);
    const rel = url.searchParams.get("path") ?? "";
    if (rel.includes("..") || rel.startsWith("/")) return json(res, 400, { error: "path outside the topic" });
    const f = (db.files[id] ?? []).find((x) => `${x.dir}/${x.name}` === rel);
    if (!f) return json(res, 404, { error: "no such file" });
    res.writeHead(200, { "Content-Type": mime(f.name), "Content-Length": f.data.length });
    return void res.end(f.data);
  }
  if ((r = /^\/api\/topics\/(\d+)\/folder\/preview$/.exec(path)) && m === "POST") {
    const id = Number(r[1]);
    const rel = String((await body(req)).path ?? "");
    if (rel.includes("..") || rel.startsWith("/")) return json(res, 400, { error: "path outside the topic" });
    const f = (db.files[id] ?? []).find((x) => `${x.dir}/${x.name}` === rel);
    if (!f) return json(res, 404, { error: "no such file" });
    const token = randomBytes(32).toString("hex");
    previews.set(token, { name: f.name, data: f.data, expires: Date.now() + 60000 });
    return json(res, 200, { url: `/preview/${token}` });
  }
  if ((r = /^\/api\/topics\/(\d+)\/folder\/in\/([^/]+)$/.exec(path)) && m === "PUT") {
    const id = Number(r[1]);
    if (!db.topics.some((t) => t.id === id)) return json(res, 404, { error: "no topic" });
    const name = decodeURIComponent(r[2]);
    if (name.startsWith(".") || name.length > 200 || name.includes("/")) return json(res, 400, { error: "bad name" });
    const data = await rawBody(req);
    const list = (db.files[id] ??= []);
    const old = list.find((f) => f.dir === "in" && f.name === name);
    if (old && url.searchParams.get("replace") !== "true") return json(res, 409, { error: "exists" });
    if (old) {
      old.data = data;
      old.mtime = Date.now();
    } else list.push({ dir: "in", name, mtime: Date.now(), data });
    return json(res, 201, { path: `in/${name}`, size: data.length });
  }
  if ((r = /^\/api\/topics\/(\d+)\/folder\/open$/.exec(path)) && m === "POST") {
    const id = Number(r[1]);
    const b = await body(req);
    if (!(db.files[id] ?? []).some((f) => `${f.dir}/${f.name}` === b.path)) return json(res, 404, { error: "no such file" });
    if (id === 1 && b.path === "out/data.bin") return json(res, 409, { error: "no display" });
    return json(res, 200, { opened: true });
  }
  if ((r = /^\/api\/threads\/(\d+)\/history$/.exec(path)) && m === "GET") {
    const id = Number(r[1]);
    if (!findThread(id)) return json(res, 404, { error: "no thread" });
    return json(res, 200, (db.history[id] ?? []).slice().sort((a, b) => a.started - b.started));
  }
  if ((r = /^\/api\/transcripts\/(\d+)\/events$/.exec(path)) && m === "GET") {
    const list = db.transcripts[Number(r[1])];
    if (!list) return json(res, 404, { error: "no transcript" });
    const after = Number(url.searchParams.get("after") ?? 0);
    const limit = Math.min(Number(url.searchParams.get("limit") ?? 200), 500);
    return json(res, 200, list.filter((e) => e.id > after).slice(0, limit));
  }
  if ((r = /^\/api\/topics\/(\d+)\/files$/.exec(path))) {
    const q = (url.searchParams.get("q") ?? "").toLowerCase();
    const list = FILES[Number(r[1])] ?? ["README.md", "docs/topic.md"];
    return json(res, 200, list.filter((f) => f.toLowerCase().includes(q)));
  }
  if ((r = /^\/api\/threads\/(\d+)\/read$/.exec(path)) && m === "POST") {
    const w = db.workers[Number(r[1])];
    if (w) w.turn = false;
    const read = db.topics.flatMap((t) => t.threads).find((t) => t.id === Number(r![1]));
    if (read) {
      read.read_at = Date.now();
      emit("visit", { thread_id: read.id, read_at: read.read_at });
    }
    return json(res, 200, { read_seq: 0 });
  }
  if ((r = /^\/api\/threads\/(\d+)\/interrupt$/.exec(path)) && m === "POST") {
    const waiting = (db.events[Number(r[1])] ?? []).filter((e) => e.kind === "user_text" && (e.body as { delivery?: string }).delivery === "queued");
    if (waiting.length) {
      for (const ev of waiting) setDelivery(Number(r[1]), ev, "failed", "not sent: you interrupted while the agent was starting");
      return json(res, 200, undefined);
    }
    if (Number(r[1]) === WORKING_THREAD && db.turn.running) {
      endTurn(true);
      return json(res, 200, undefined);
    }
    return json(res, 409, { error: "no worker running" });
  }
  if ((r = /^\/api\/threads\/(\d+)\/rewind$/.exec(path)) && m === "POST") {
    const id = Number(r[1]);
    if (!findThread(id)) return json(res, 404, { error: "no such thread" });
    const b = await body(req);
    const list = (db.events[id] ??= []);
    const target = list.find((e) => e.id === Number(b.event_id) && e.kind === "user_text");
    if (!target) return json(res, 404, { error: "no such message" });
    if (id === WORKING_THREAD && db.turn.running) return json(res, 409, { error: "the agent is working; rewind when it is idle" });
    const dry = b.dry_run !== false;
    const gone = list.filter((e) => e.seq >= target.seq);
    const hidden = gone.filter((e) => e.kind === "user_text" || e.kind === "assistant_text").length;
    const text = String((target.body as { text: string }).text);
    if (!dry) {
      db.events[id] = list.filter((e) => e.seq < target.seq);
      addEvent(id, "marker", { kind: "rewind", text: "Rewound to an earlier message" }, "system");
    }
    return json(res, 200, { dry_run: dry, hidden, text });
  }
  if ((r = /^\/api\/threads\/(\d+)\/commands$/.exec(path)) && m === "GET") {
    if (!findThread(Number(r[1]))) return json(res, 404, { error: "no such thread" });
    return json(res, 200, [
      ...FAKE_NIER_COMMANDS.map(([name, desc, client]) => ({ name, desc, kind: "nier", client })),
      ...FAKE_SKILLS.map(([name, desc]) => ({ name, desc, kind: "skill", client: false })),
    ]);
  }
  if ((r = /^\/api\/threads\/(\d+)\/command$/.exec(path)) && m === "POST") {
    const id = Number(r[1]);
    const f = findThread(id);
    if (!f) return json(res, 404, { error: "no such thread" });
    const b = await body(req);
    const name = String(b.name ?? "");
    if (FAKE_BLOCKED.includes(name) || !FAKE_NIER_COMMANDS.some((c) => c[0] === name)) return json(res, 400, { error: `/${name} is not available in Nier` });
    if ((name === "compact" || name === "clear") && id === WORKING_THREAD && db.turn.running) return json(res, 409, { error: "the agent is working; run it when it is idle" });
    if (name === "compact") {
      addEvent(id, "marker", { kind: "compact", text: "Conversation compacted" }, "system");
      return json(res, 200, { done: true });
    }
    if (name === "clear") {
      addEvent(id, "marker", { kind: "clear", text: "Context cleared" }, "system");
      return json(res, 200, { done: true });
    }
    if (name === "cost") return json(res, 200, { done: true, note: "This topic cost 12 points" });
    return json(res, 200, { done: true, note: `Engine ${f.thread.engine}, model opus, permission mode ${f.topic.perm_mode}` });
  }
  if ((r = /^\/api\/threads\/(\d+)\/background$/.exec(path)) && m === "POST") {
    if (!findThread(Number(r[1]))) return json(res, 404, { error: "no such thread" });
    if (Number(r[1]) !== WORKING_THREAD || !db.turn.running) return json(res, 409, { error: "no worker is running" });
    if (!buildActivity().tools.some((t) => t.running)) return json(res, 409, { error: "no command is running in the foreground" });
    return json(res, 200, { backgrounded: true });
  }
  if ((r = /^\/api\/threads\/(\d+)\/mode$/.exec(path)) && m === "POST") {
    const f = findThread(Number(r[1]));
    const b = await body(req);
    if (f) f.topic.perm_mode = String(b.mode);
    return json(res, 200, { mode: b.mode, effective: f && f.thread.engine !== "claude-code" ? "auto" : b.mode });
  }
  if ((r = /^\/api\/threads\/(\d+)\/engine$/.exec(path)) && m === "POST") {
    const f = findThread(Number(r[1]));
    const b = await body(req);
    if (!f) return json(res, 404, { error: "no such thread" });
    const to = String(b.engine);
    if (f.thread.engine === to) return json(res, 200, { engine: to, applies: "next_start", auto: to !== "claude-code" });
    if (workingThreadId(f.thread.id) || (f.thread.id === WORKING_THREAD && db.turn.running)) return json(res, 409, { error: "the agent is working; change the engine when it is idle" });
    const label = (e: string) => ({ "claude-code": "Claude Code", codex: "Codex" })[e] ?? e;
    addEvent(f.thread.id, "marker", { kind: "engine", text: `Engine changed: ${label(f.thread.engine)} \u2192 ${label(to)}, resumes from the record at the next message`, from: f.thread.engine, to, session_id: null }, "system");
    f.thread.engine = to;
    emit("topics", { type: "topics" });
    return json(res, 200, { engine: to, applies: "next_start", auto: to !== "claude-code" });
  }
  return json(res, 404, { error: "not found" });
}

createServer((req, res) => {
  handle(req, res).catch((e: unknown) => {
    json(res, 500, { error: String(e) });
  });
}).listen(PORT, "127.0.0.1", () => {
  process.stdout.write(`fake nier server on http://127.0.0.1:${PORT} (auto ${AUTO ? "on" : "off"})\n`);
});
