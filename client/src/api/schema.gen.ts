// Generated from the server's OpenAPI document. Do not edit.
// Regenerate: UPDATE_SCHEMA_TS=1 cargo test -p nier --test schema_ts

export interface AcceptAllAgentIn {
  dry_run?: boolean;
  run_id?: number | null;
}

export interface AcceptAllIn {
  dry_run?: boolean;
  run_id?: number | null;
}

export interface AcceptAllLine {
  action: string;
  proposal_id: number;
  result: string;
  said?: Said | null;
  target?: string | null;
}

export interface AcceptIn {
  action?: string | null;
  dry_run?: boolean;
  target?: string | null;
}

export interface AcceptOut {
  change: ChangeOut;
  dry_run: boolean;
  proposal_id: number;
  state: string;
}

export type AccountState = { kind: "read" } | { kind: "waiting" } | { how: string; kind: "signed_out" } | { kind: "api_key" } | { kind: "not_given" } | { kind: "not_serving" } | { kind: "failed"; message: string };

export interface AccountUsage {
  name?: string | null;
  read_at?: number | null;
  state: AccountState;
  windows: LimitWindow[];
}

export interface ActivityTool {
  arg: string;
  background: boolean;
  id: string;
  name: string;
  out: string[];
  res: string;
  running: boolean;
}

export interface ActivityView {
  catch_up?: CatchUpProgress | null;
  elapsed_ms: number;
  queued: number;
  running: boolean;
  started: number;
  thread_id: number;
  tokens: number;
  tools: ActivityTool[];
  verb: string;
}

export interface AgentItem {
  after_item?: number | null;
  blocking: boolean;
  closed_line?: string | null;
  created: number;
  due: boolean;
  id: number;
  kind: string;
  not_before?: number | null;
  owner: string;
  short: string;
  state: string;
  text: string;
  topic_id?: number | null;
}

export interface AgentThread {
  archived: boolean;
  id: number;
  last_activity?: number | null;
  state: string;
  title: string;
}

export interface AgentTopic {
  blocking_items: number;
  default_engine: string;
  doc_page?: string | null;
  goal?: string | null;
  id: number;
  kind: string;
  last_activity?: number | null;
  last_line?: string | null;
  moved_to?: MovedTo | null;
  name: string;
  needs_you: boolean;
  notes?: string | null;
  open_items: number;
  private: boolean;
  started: boolean;
  state: string;
  threads: AgentThread[];
  updated: number;
}

export interface AgentTranscript {
  bytes: number;
  cull_reason?: string | null;
  ended?: number | null;
  engine: string;
  first_user: string[];
  id: number;
  origin: string;
  session_id: string;
  start_cwd?: string | null;
  started: number;
  state: string;
  thread_id?: number | null;
  title?: string | null;
  topic_id?: number | null;
  user_msgs: number;
}

export interface AllHit {
  archived: boolean;
  event_id?: number | null;
  kind: string;
  seq?: number | null;
  snippet: string;
  thread_id?: number | null;
  thread_title?: string | null;
  topic_id: number;
  topic_name: string;
  transcript_id?: number | null;
  ts: number;
}

export interface AnswerIn {
  allow?: boolean | null;
  answers?: ({ [key: string]: string }) | null;
  choice?: string | null;
  text?: string | null;
}

export interface AnswerOut {
  answered: boolean;
  delivered: boolean;
}

export type AppSender = { kind: "agent"; thread: string; thread_id: number; topic: string; topic_id: number } | { kind: "app" };

export interface AppliedView {
  action: string;
  actor: string;
  applied: number;
  id: number;
  proposal_id?: number | null;
  said?: Said | null;
  summary: string;
  target?: string | null;
  topic?: string | null;
  topic_id?: number | null;
  undone?: number | null;
}

export interface ArchiveThreadIn {
  dry_run?: boolean;
}

export interface AttachIn {
  dry_run?: boolean;
  thread?: string | null;
  topic: string;
}

export interface BootHealthOut {
  api: number;
  build: string;
  done?: number | null;
  error: string;
  io?: number | null;
  ok: boolean;
  pending?: number[];
  phase: HealthPhase;
  pid: number;
  since: number;
  step: BootStep;
  total?: number | null;
}

export type BootStep = "open" | "backup" | "migrate" | "startup";

export interface BtwIn {
  question: string;
}

export interface BtwOut {
  answer: string;
}

export interface CatchUpProgress {
  done: number;
  total: number;
}

export interface ChangeOut {
  action: string;
  changed: boolean;
  dry_run: boolean;
  hint?: string | null;
  id?: number | null;
  plan: string[];
  plan_said?: Said[];
  said?: Said | null;
  summary: string;
  topic_id?: number | null;
  transcript_ids?: number[];
}

export interface ChatOut {
  thread_id: number;
  topic_id: number;
}

export interface ChildPage {
  path: string;
  summary?: string | null;
  title: string;
}

export interface Choice {
  id: string;
  label: string;
  said?: Said | null;
}

export interface CloseIn {
  dry_run?: boolean;
  note?: string | null;
}

export interface ClosedItem {
  at: number;
  by?: string | null;
  can_run_again: boolean;
  fail: boolean;
  id: number;
  kind: string;
  line: string;
  owner: string;
  said?: ItemSaid | null;
  short: string;
  state: string;
  sudo: boolean;
  text: string;
  topic_id: number;
}

export interface ClosedView {
  blocking: boolean;
  fail: boolean;
  line: string;
  log: string[];
}

export interface CommandIn {
  arg?: string | null;
  name: string;
}

export interface CommandOut {
  done: boolean;
  note?: string | null;
}

export interface CommandView {
  client: boolean;
  desc: string;
  kind: string;
  name: string;
}

export interface CommitView {
  date: number;
  hash: string;
  subject: string;
}

export interface ConnectIn {
  code: string;
  name: string;
}

export interface CreateIn {
  dry_run?: boolean;
  engine?: string | null;
  goal?: string | null;
  kind: string;
  name: string;
  state?: string | null;
}

export interface CreateItemIn {
  after_item?: number | null;
  dry_run?: boolean;
  kind: string;
  not_before?: string | null;
  owner: Owner;
  text: string;
  topic: string;
}

export interface CreateTopic {
  engine?: string | null;
  kind: TopicKind;
  name: string;
  parent_topic?: number | null;
}

export interface CullIn {
  dry_run?: boolean;
  reason: string;
}

export interface Culled {
  aborted: number;
  empty: number;
  internal: number;
  mirror: number;
}

export interface CulledReport {
  bytes: number;
  dry_run: boolean;
  files: number;
  sessions: number;
  skipped: number;
}

export interface DefaultEngineOut {
  default_engine: string;
}

export interface Deletion {
  age_days: number;
  path: string;
  topic_id: number;
}

export interface DiskView {
  free_bytes: number;
  full: boolean;
  low: boolean;
  path: string;
}

export interface Dispatch {
  answer?: string | null;
  event_id: number;
  message: string;
  private: boolean;
  seen: boolean;
  sent_at: number;
  state: DispatchState;
  thread_id: number;
  topic: string;
  topic_id: number;
}

export type DispatchState = "not_delivered" | "waiting" | "working" | "finished" | "answered" | "no_answer";

export interface DryRunIn {
  dry_run?: boolean;
}

export interface Edits {
  action?: string | null;
  target?: string | null;
}

export interface EngineIn {
  engine: string;
}

export interface EngineOut {
  applies: string;
  auto: boolean;
  engine: string;
}

export interface EngineUsage {
  accounts: AccountUsage[];
  from: UsageFrom;
  key: string;
  label: string;
  left_pct?: number | null;
  none_available: boolean;
  out: OutAccount[];
  pool?: PoolFamily | null;
  status: LeftStatus;
  why?: string | null;
  why_said?: Said | null;
}

export interface EngineView {
  capabilities: string[];
  default_effort?: string | null;
  default_model?: string | null;
  efforts: string[];
  label: string;
  models: ModelChoice[];
  models_error?: string | null;
  name: string;
  switched_off?: boolean;
}

export interface EventView {
  body: unknown;
  from_app?: AppSender | null;
  id: number;
  kind: string;
  role: string;
  seq: number;
  thread_id: number;
  ts: number;
}

export interface FileEntry {
  backed_up: boolean;
  dir: string;
  mtime: number;
  path: string;
  size: number;
}

export interface FolderRow {
  id: number;
  kind: string;
  moved_at?: number | null;
  path: string;
  topic_id: number;
}

export interface Front {
  name?: string | null;
  status?: string | null;
  summary?: string | null;
}

export interface GroupAttachIn {
  dry_run?: boolean;
  group: string;
  thread?: string | null;
  topic: string;
}

export interface HealthOut {
  api: number;
  as_of?: number | null;
  build: string;
  db: boolean;
  delivering: number;
  disk_free: number;
  disk_full: boolean;
  mirror?: boolean | null;
  ok: boolean;
  phase: HealthPhase;
  pid: number;
  workers: number;
}

export type HealthPhase = "migrating" | "ready";

export interface HeldRow {
  created: number;
  id: number;
  text: string;
}

export interface HistoryEntry {
  ended?: number | null;
  engine: string;
  events: number;
  import_state: string;
  last_change?: number | null;
  origin: string;
  session_id: string;
  settles_at?: number | null;
  started: number;
  title?: string | null;
  transcript_id: number;
  user_msgs: number;
}

export interface HookAddressIn {
  url: string;
}

export interface HookAddressOut {
  app_port: number;
  error?: string | null;
  port: number;
  status: string;
  url?: string | null;
}

export interface HookCheck {
  header: string;
  kind: string;
  text?: string | null;
}

export interface ImportIn {
  dry_run?: boolean;
  map?: { [key: string]: string };
}

export interface ImportReport {
  added: number;
  adopted: number;
  created_topics: number;
  dry_run: boolean;
  lines: PlanLine[];
  skipped_other_owner: number;
}

export interface IndexEntry {
  audience?: string | null;
  children: ChildPage[];
  path: string;
  status?: string | null;
  summary?: string | null;
  title: string;
  tools: string[];
}

export interface IndexSection {
  entries: IndexEntry[];
  id: string;
  title: string;
}

export interface InfoIn {
  doc_page?: string | null;
  dry_run?: boolean;
  goal?: string | null;
  notes?: string | null;
}

export interface InfoPatch {
  doc_page?: string | null;
  goal?: string | null;
  notes?: string | null;
}

export interface ItemAnswer {
  also?: string | null;
  answers?: ({ [key: string]: string }) | null;
  choice?: string | null;
  note?: string | null;
  text?: string | null;
  topic_id?: number | null;
}

export interface ItemOut {
  changed: boolean;
  dry_run: boolean;
  hint?: string | null;
  id?: number | null;
  item?: AgentItem | null;
  plan?: string[];
}

export interface ItemResult {
  created: boolean;
  event_id?: number | null;
  name?: string | null;
  said?: Said | null;
  summary: string;
  thread_id?: number | null;
  topic_id?: number | null;
}

export interface ItemSaid {
  closed_line?: Said | null;
  text?: Said | null;
}

export interface ItemView {
  after: number[];
  allow_other: boolean;
  blocking: boolean;
  body?: string | null;
  choices: Choice[];
  closed?: ClosedView | null;
  cmd?: string | null;
  created: number;
  event_id?: number | null;
  id: number;
  kind: string;
  name?: string | null;
  no_wait?: boolean;
  origin?: string | null;
  owner: string;
  plain?: string | null;
  plan?: string | null;
  preface?: string | null;
  progress?: number | null;
  questions?: unknown;
  result?: ItemResult | null;
  run?: RunView | null;
  run_note?: string | null;
  said?: ItemSaid | null;
  selected?: Selected | null;
  short: string;
  similar?: SimilarTopic | null;
  source?: SourceRef | null;
  state: string;
  sudo: boolean;
  task_note?: string | null;
  task_state?: TaskState | null;
  text: string;
  thread_id: number;
  tool?: ToolView | null;
  topic_closed: boolean;
  topic_id: number;
  wait?: WaitView | null;
  what?: string | null;
}

export type Kind = "tasks" | "goals" | "topics" | "threads";

export interface KindIn {
  kind: TopicKind;
}

export interface LargeMove {
  path: string;
  size: number;
  status: string;
  to: string;
  topic_id: number;
}

export interface LargeReport {
  bytes: number;
  dry_run: boolean;
  moved: number;
  moves: LargeMove[];
}

export interface LastSignal {
  summary: string;
  ts: number;
}

export type LeftStatus = "green" | "amber" | "red" | "unknown";

export interface LimitWindow {
  key: string;
  resets_at?: number | null;
  used_pct: number;
}

export interface ListenerIn {
  check?: HookCheck | null;
  effect: string;
  effect_text: string;
  every_min?: number | null;
  field?: string | null;
  field_values?: (string[]) | null;
  name: string;
  proof?: string | null;
  source: string;
  target?: string | null;
  with_text: boolean;
}

export interface ListenerRow {
  agreed_at: number;
  created: number;
  effect: string;
  effect_text: string;
  every_min?: number | null;
  fails: number;
  field?: string | null;
  held_at?: number | null;
  held_by?: string | null;
  hook_id?: string | null;
  id: number;
  last_call?: number | null;
  last_call_note?: string | null;
  last_check?: number | null;
  last_error?: string | null;
  last_good?: number | null;
  lost: number;
  made_by: string;
  name: string;
  next_check?: number | null;
  off_by?: string | null;
  proof?: string | null;
  proof_seen?: string | null;
  source: string;
  target?: string | null;
  thread_id: number;
  with_text: boolean;
}

export type ListenerView = ListenerRow & ({ check?: HookCheck | null; field_values?: (string[]) | null; last_signal?: LastSignal | null; local_url?: string | null; outside_url?: string | null; port_error?: string | null; reason?: string | null; secret_set: boolean; status: Status; today: Today; waiting: number });

export interface ListenersOut {
  listeners: ListenerView[];
}

export interface LowDiskReport {
  dry_run: boolean;
  entries: SweepEntry[];
  errors: number;
  free_before: number;
  freed: number;
  kept_live: number;
  kept_process: number;
  kept_recent: number;
  mode: Mode;
  not_needed: number;
  removed: number;
  skipped: SweepSkip[];
}

export interface MeView {
  as_of?: number | null;
  host_label?: string | null;
  mirror: boolean;
  phone: boolean;
  read_only: boolean;
}

export interface MergeIn {
  dry_run?: boolean;
  into: string;
}

export interface MessageIn {
  client_id?: string | null;
  now?: boolean | null;
  text: string;
  unseen?: number[];
}

export interface MessageOut {
  event_id?: number | null;
  held_id?: number | null;
  overtaken?: number[];
}

export type Mode = "low" | "urgent" | "size";

export interface ModeIn {
  mode: string;
}

export interface ModelChoice {
  group: string;
  id: string;
  label: string;
  provider?: string | null;
}

export interface ModelIn {
  effort?: string | null;
  model?: string | null;
}

export interface ModelOut {
  applies: string;
  effort?: string | null;
  model?: string | null;
}

export interface MoveEventsIn {
  dry_run?: boolean;
  from_event: number;
  to_event?: number | null;
  to_thread: number;
}

export interface MoveIn {
  area: string;
  dry_run?: boolean;
  thread_name?: string | null;
}

export interface MoveThreadIn {
  dry_run?: boolean;
  to: string;
}

export interface MovedTo {
  thread_id: number;
  topic_id: number;
}

export interface OpenIn {
  path: string;
}

export interface OpenOut {
  created: boolean;
  folder: string;
  id: number;
  live_worker: boolean;
}

export interface OpenTopic {
  create?: boolean;
  name: string;
}

export interface OptionIn {
  ticked?: boolean | null;
}

export interface OptionView {
  default: boolean;
  description: string;
  group: string;
  id: string;
  name: string;
  set_by?: string | null;
  shown: boolean;
  ticked?: boolean | null;
  unavailable?: string | null;
  unavailable_said?: Said | null;
}

export interface OptionsView {
  options: OptionView[];
}

export interface OutAccount {
  name?: string | null;
  reason: OutReason;
  until?: number | null;
}

export type OutReason = { how: string; kind: "signed_out" } | { kind: "not_serving" } | { kind: "limit"; window: string };

export type Owner = "person" | "agent";

export interface OwnerIn {
  dry_run?: boolean;
  owner: Owner;
}

export interface PageView {
  front?: Front | null;
  mtime: number;
  path: string;
  repo: string;
  size: number;
  text: string;
  title: string;
}

export interface PairView {
  expires: number;
  svg: string;
  url: string;
}

export interface PendingView {
  allow_other: boolean;
  choices: Choice[];
  created: number;
  id: number;
  kind: string;
  needs_you: boolean;
  payload: unknown;
  summary: string;
  thread_id: number;
}

export interface PermissionsView {
  mode: string;
  rules: RuleView[];
}

export type Phase = "running" | "done" | "failed" | "rolled_back";

export interface PhoneRow {
  created: number;
  id: number;
  last_seen: number;
  name: string;
  refused_at?: number | null;
  refused_from?: string | null;
}

export interface PhonesView {
  on: boolean;
  os: string;
  phones: PhoneRow[];
}

export interface PinIn {
  pinned: boolean;
}

export interface PlanLine {
  action: string;
  file: string;
  kind: string;
  line: number;
  skipped?: string | null;
  target: Target;
  text: string;
}

export interface PlanPrice {
  currency: string;
  engine: string;
  price: number;
}

export interface PlanPriceIn {
  currency: string;
  price?: number | null;
}

export interface PoolCap {
  name: string;
  resets_at?: number | null;
  used_pct: number;
}

export interface PoolDay {
  account_pct: number;
  eur: number;
  ts: number;
}

export interface PoolFamily {
  banked: number;
  caps: PoolCap[];
  days: PoolDay[];
  forecast?: PoolForecast | null;
  name: string;
  on_credits: number;
  serving: number;
  status: PoolStatus;
  today_eur: number;
  today_pct: number;
  total: number;
  week_eur: number;
  week_pct: number;
  why?: string | null;
}

export interface PoolForecast {
  dry_at?: number | null;
  holds_with_banked: boolean;
  left_accounts: number;
  next_week_have?: number | null;
  next_week_needed?: number | null;
  shortfall_pct?: number | null;
}

export type PoolStatus = "green" | "amber" | "red";

export interface PreviewIn {
  path: string;
}

export interface PreviewOut {
  url: string;
}

export interface ProposalRow {
  action: string;
  applied_note?: string | null;
  created: number;
  decided?: number | null;
  group_key?: string | null;
  id: number;
  reason: string;
  run_id: number;
  state: string;
  subject: string;
  target?: string | null;
  topic_id?: number | null;
  topic_state?: string | null;
  transcript_ids?: string | null;
}

export type ProposalView = ProposalRow & ({ topic: string });

export interface ProposeIn {
  dry_run?: boolean;
}

export interface PutSlots {
  slots: (number | null)[];
}

export interface ReadIn {
  seq?: number | null;
}

export interface RefreshOut {
  ok: boolean;
  outcome: string;
}

export interface RefuseIn {
  dry_run?: boolean;
  reason?: string | null;
}

export interface RemovedOut {
  applies: string;
  removed: boolean;
}

export interface RenameIn {
  dry_run?: boolean;
  name: string;
}

export interface RenameThreadIn {
  dry_run?: boolean;
  title: string;
}

export interface ReopenIn {
  dry_run?: boolean;
}

export interface RepoIn {
  address: string;
}

export interface RepoIndex {
  repo: string;
  sections: IndexSection[];
}

export interface RepoInfo {
  available: boolean;
  kind: string;
  name: string;
}

export interface RepoView {
  address: string;
  company: boolean;
  error?: string | null;
  name: string;
  read_at?: number | null;
  set_by_config: boolean;
  title: string;
}

export interface RetentionIn {
  dry_run?: boolean | null;
}

export interface RetentionReport {
  deletions: Deletion[];
  dry_run: boolean;
}

export interface ReviewedIn {
  dry_run?: boolean;
  id: number;
  reason: string;
  subject: UpdateSubject;
}

export interface ReviewedOut {
  left: number;
}

export interface RewindIn {
  dry_run?: boolean;
  event_id: number;
}

export interface RewindOut {
  dry_run: boolean;
  hidden: number;
  text: string;
}

export interface Roadmap {
  chapters: RoadmapChapter[];
}

export interface RoadmapChapter {
  done: number;
  loose: RoadmapNode[];
  name: string;
  nodes: RoadmapNode[];
  topic_id: number;
  total: number;
}

export type RoadmapKind = "task" | "question" | "option" | "script" | "gate";

export interface RoadmapNode {
  after: string[];
  at?: number | null;
  event_id?: number | null;
  id: string;
  item_id?: number | null;
  kind: RoadmapKind;
  state: RoadmapState;
  sub?: string | null;
  text: string;
  thread_id?: number | null;
  topic_id: number;
}

export type RoadmapState = "done" | "run" | "you" | "ready" | "lock" | "skip" | "gate";

export interface RootTestIn {
  topic: string;
}

export interface RuleView {
  id: number;
  rule: string;
}

export interface RunRow {
  created: number;
  finished?: number | null;
  folders: number;
  id: number;
  kind: string;
  state: string;
  topic_id?: number | null;
}

export interface RunView {
  exit_code?: number | null;
  lines: string[];
  log_path?: string | null;
  state: string;
}

export interface Said {
  args?: { [key: string]: unknown };
  key: string;
  text: string;
}

export interface Saved {
  path: string;
  size: number;
}

export interface ScanBody {
  dry_run?: boolean;
}

export interface ScanIn {
  dry_run?: boolean;
}

export interface ScanReport {
  culled: Culled;
  dry_run: boolean;
  found: number;
  imported_events: number;
  job: number;
  linked: number;
  redacted_events: number;
  unsorted_groups: number;
}

export interface SearchHit {
  event_id: number;
  seq: number;
  snippet: string;
  thread_id: number;
  topic_id: number;
  ts: number;
}

export interface SecretIn {
  secret: string;
}

export interface SecretOut {
  address: string;
  secret?: string | null;
}

export interface Selected {
  choice?: string | null;
  note?: string | null;
}

export interface SignalRow {
  acted_at?: number | null;
  body?: string | null;
  event_id?: number | null;
  exit_code?: number | null;
  id: number;
  result?: string | null;
  state: string;
  summary: string;
  ts: number;
}

export interface SignalsOut {
  signals: SignalRow[];
}

export interface SimilarTopic {
  name: string;
  topic_id: number;
}

export interface SlotsView {
  pinned: boolean[];
  slots: (number | null)[];
}

export interface SourceRef {
  file: string;
  line: number;
}

export interface SplitIn {
  dry_run?: boolean;
  parts: SplitPart[];
}

export interface SplitOut {
  dry_run: boolean;
  id?: number | null;
  plan: string[];
  plan_said?: Said[];
  said?: Said | null;
  summary: string;
  topics: SplitTopic[];
}

export interface SplitPart {
  goal?: string | null;
  name: string;
  range?: SplitRange | null;
  threads?: number[];
}

export interface SplitRange {
  from_event: number;
  thread_id: number;
  to_event?: number | null;
}

export interface SplitTopic {
  name: string;
  thread_id: number;
  topic_id: number;
}

export interface StartedOut {
  started: boolean;
}

export type StatsAbout = "topics" | "money";

export interface StatsAccountUse {
  label?: string | null;
  plan?: StatsPlan | null;
  week_eur?: number | null;
  week_pct?: number | null;
  week_resets_ms?: number | null;
}

export interface StatsDay {
  cache_read_tokens?: number | null;
  eur?: number | null;
  pct?: number | null;
  tokens?: number | null;
  topics: StatsDayTopic[];
  ts: number;
}

export interface StatsDayTopic {
  cache_read_tokens?: number | null;
  eur?: number | null;
  name: string;
  pct?: number | null;
  tokens?: number | null;
}

export interface StatsGroup {
  about?: StatsAbout | null;
  accounts: StatsAccountUse[];
  cache_read_tokens?: number | null;
  currency?: string | null;
  days: StatsDay[];
  key: string;
  label: string;
  outside: StatsOutside[];
  shared?: StatsShared | null;
  today_eur?: number | null;
  today_pct?: number | null;
  tokens?: number | null;
  topics: StatsTopic[];
  total_eur?: number | null;
  total_pct?: number | null;
  warm_eur?: number | null;
  warm_pct?: number | null;
  warms?: boolean | null;
  week_eur?: number | null;
  week_pct?: number | null;
  week_start_ms: number;
}

export interface StatsModel {
  cache_read_tokens?: number | null;
  eur?: number | null;
  model: string;
  pct?: number | null;
  tokens?: number | null;
}

export interface StatsOutside {
  eur?: number | null;
  hint: string;
  hint_said?: Said | null;
  label: string;
  pct?: number | null;
}

export interface StatsPage {
  group_label: string;
  groups: StatsGroup[];
  pending: boolean;
}

export interface StatsPlan {
  bonus?: number | null;
  capacity?: number | null;
  month_end_ms?: number | null;
  month_label?: string | null;
  month_used?: number | null;
  net_eur?: number | null;
  price_eur?: number | null;
  rate?: number | null;
  unused?: number | null;
  used?: number | null;
  used_eur?: number | null;
}

export interface StatsShared {
  banked: number;
  caps: PoolCap[];
  forecast?: PoolForecast | null;
  on_credits: number;
  serving: number;
  status: PoolStatus;
  total: number;
  why?: string | null;
}

export interface StatsTopic {
  cache_read_tokens?: number | null;
  conversations?: number | null;
  eur?: number | null;
  models?: (StatsModel[]) | null;
  name: string;
  pct?: number | null;
  tokens?: number | null;
  warm_eur?: number | null;
}

export type StatsView = { model: "stats"; page: StatsPage };

export type Status = "off" | "topic_paused" | "needs_secret" | "on_hold" | "failing" | "waiting" | "running" | "listening";

export interface StatusView {
  available: boolean;
  check_error?: string | null;
  checked_with: string;
  claude_newer: boolean;
  claude_version?: string | null;
  current: string;
  enabled: boolean;
  latest?: string | null;
  state?: UpdateState | null;
}

export interface Step {
  arg?: string | null;
  m?: string | null;
  note?: string | null;
  out?: string | null;
  res?: string | null;
  tool?: string | null;
}

export type StreamMsg = { event: EventView; thread_id: number; type: "event" } | { state: string; thread_id: number; type: "worker" } | { kind: string; open: boolean; pending_id: number; thread_id: number; type: "pending" } | { text: string; thread_id: number; type: "button"; verb: string } | ItemView & ({ type: "item" }) | { agents: SubAgentView[]; thread_id: number; type: "subagents" } | ActivityView & ({ type: "activity" }) | { pinned: boolean[]; slots: (number | null)[]; type: "slots" } | { error?: string | null; event_id: number; state: string; thread_id: number; type: "delivery" } | { meta: WorkerMeta; thread_id: number; type: "worker_meta" } | { items: HeldRow[]; thread_id: number; type: "held" } | { tasks: TaskLine[]; thread_id: number; type: "tasks" } | { as_of: number; type: "snapshot" } | { type: "topics" } | { topic_id: number; type: "listeners" } | { type: "rules" } | { read_at: number; thread_id: number; type: "visit" } | { name: string; type: "phone" } | { free_bytes: number; full: boolean; low: boolean; path: string; type: "disk" } | { api: number; build: string; disk: DiskView; type: "hello" };

export interface SubAgentView {
  access?: string | null;
  active_ms: number;
  active_until?: number | null;
  agreed_words?: string | null;
  answered_by?: string | null;
  background: boolean;
  cache_read_tokens: number;
  cache_write_tokens: number;
  can_stop?: boolean;
  depth: number;
  desc: string;
  effort: string;
  ended?: number | null;
  engine?: string;
  folder?: string | null;
  id: string;
  input_tokens: number;
  kind: string;
  last_active: number;
  managed_profile?: string | null;
  model: string;
  network?: boolean | null;
  now: string;
  output_tokens: number;
  parent?: string | null;
  prompt: string;
  reason?: string | null;
  started: number;
  state: string;
  thread_id: number;
  tokens: number;
  turns: number;
  type: string;
}

export interface SweepEntry {
  bytes: number;
  kind: string;
  path: string;
  status: string;
  topic_id: number;
}

export interface SweepIn {
  dry_run?: boolean;
  low_disk?: boolean;
}

export interface SweepReport {
  asked: number;
  bytes: number;
  dry_run: boolean;
  entries: SweepEntry[];
  errors: number;
  skipped: SweepSkip[];
  targets: number;
  worktrees: number;
}

export interface SweepSkip {
  path: string;
  reason: string;
  topic_id: number;
}

export type Switch = "on" | "hold" | "off";

export interface SwitchIn {
  to: Switch;
}

export interface Target {
  general: boolean;
  new_topic?: string | null;
  topic_id?: number | null;
}

export interface TaskLine {
  id: string;
  note?: string | null;
  progress?: number | null;
  state: TaskState;
  text: string;
}

export type TaskState = "todo" | "run" | "done";

export interface ThreadAccount {
  account?: string | null;
  last_at?: number | null;
  next?: string | null;
  reason?: string | null;
  sticky_until?: number | null;
  thread_id: number;
}

export interface ThreadCreateIn {
  dry_run?: boolean;
  engine?: string | null;
  name: string;
}

export interface ThreadCreateOut {
  changed: boolean;
  dry_run: boolean;
  engine: string;
  name: string;
  plan: string[];
  thread_id?: number | null;
  topic_id: number;
}

export interface ThreadEngineIn {
  dry_run?: boolean;
  effort?: string | null;
  engine: string;
  model?: string | null;
}

export interface ThreadEngineOut {
  applies?: string | null;
  auto: boolean;
  changed: boolean;
  dry_run: boolean;
  effort?: string | null;
  engine: string;
  model?: string | null;
  plan: string[];
  thread_id: number;
}

export interface ThreadRow {
  archived: boolean;
  created: number;
  depth: number;
  effort?: string | null;
  engine: string;
  id: number;
  model?: string | null;
  parent_thread_id?: number | null;
  read_at?: number | null;
  state: string;
  title: string;
  topic_id: number;
}

export type ThreadView = ThreadRow & ({ effort_effective?: string | null; last_activity?: number | null; live: string; model_effective?: string | null });

export interface Today {
  prompts: number;
  runs: number;
  signals: number;
}

export interface TodoImportIn {
  dry_run?: boolean | null;
  map?: ({ [key: string]: string }) | null;
}

export interface ToldIn {
  on: boolean;
}

export type ToldKind = "topic" | "needed" | "repo" | "habit" | "coding" | "outside";

export interface ToldRule {
  always: boolean;
  bytes: number;
  changed_at?: number | null;
  company: boolean;
  depends: string[];
  engines: string[];
  from: string;
  given: boolean;
  id: string;
  kind: ToldKind;
  new_text?: string | null;
  on: boolean;
  order: number;
  replaced_by?: string | null;
  text: string;
  tick: boolean;
  title: string;
  unavailable?: Unavailable | null;
  why: string;
}

export interface ToldRules {
  repo?: RepoView | null;
  rules: ToldRule[];
}

export interface ToolView {
  input: unknown;
  name: string;
}

export type TopicKind = "area" | "task" | "general" | "chat";

export interface TopicOut {
  changed: boolean;
  dry_run: boolean;
  hint?: string | null;
  id?: number | null;
  plan?: string[];
  topic?: AgentTopic | null;
}

export interface TopicRow {
  created: number;
  default_engine: string;
  doc_page?: string | null;
  folder: string;
  goal?: string | null;
  id: number;
  kind: string;
  name: string;
  notes?: string | null;
  perm_mode: string;
  private: boolean;
  state: string;
  updated: number;
}

export type TopicView = TopicRow & ({ blocking_items: number; home: string; last_activity?: number | null; last_line?: string | null; moved_to?: MovedTo | null; needs_you: boolean; open_items: number; role?: string | null; scratch: string; started: boolean; threads: ThreadView[] });

export interface TranscriptChangeOut {
  action: string;
  changed: boolean;
  dry_run: boolean;
  hint?: string | null;
  id?: number | null;
  plan: string[];
  summary: string;
  transcript_ids: number[];
}

export interface Unavailable {
  tag: string;
  why: string;
  why_said?: Said | null;
}

export interface UndoBody {
  dry_run?: boolean;
}

export interface UndoIn {
  dry_run?: boolean;
}

export interface UndoOut {
  applied_id: number;
  changes: string[];
  changes_said?: Said[];
  dry_run: boolean;
  hint?: string | null;
  undone: boolean;
}

export interface UpdateAnswerIn {
  choice: UpdateChoice;
  words?: string | null;
}

export interface UpdateChange {
  applied_id: number;
  summary: string;
  undone: boolean;
}

export type UpdateChanger = "you" | "agent" | "unknown";

export type UpdateChoice = "accept" | "later" | "skip" | "stop";

export interface UpdateCount {
  action: string;
  count: number;
}

export interface UpdateItemIn {
  after_item?: number | null;
  dry_run?: boolean;
  not_before?: string | null;
  text?: string | null;
  topic?: string | null;
}

export interface UpdateKept {
  id: number;
  label: string;
  reason: string;
  subject: UpdateSubject;
}

export interface UpdateLeft {
  id: number;
  label: string;
  subject: UpdateSubject;
  topic_id?: number | null;
}

export interface UpdateLeftOut {
  left: UpdateLeft[];
  may_change: Kind[];
  prompt: string;
  reviewed: number;
  run: number;
  total: number;
}

export interface UpdatePromptView {
  condition: string;
  effort: string;
  found: number;
  id: string;
  item_id?: number | null;
  may_change: Kind[];
  model: string;
  never_touches: string;
  prompt: string;
  run?: UpdateRunView | null;
  state: string;
  subject?: UpdateSubject | null;
  thread_id?: number | null;
  title: string;
  waits?: UpdateWaits | null;
  why: string;
  words?: string | null;
}

export interface UpdateRefusal {
  by?: UpdateChanger | null;
  what: string;
  why: string;
}

export interface UpdateRow {
  id: number;
  label: string;
  subject: UpdateSubject;
}

export interface UpdateRunView {
  changes: UpdateCount[];
  ended?: number | null;
  id: number;
  kept: UpdateKept[];
  left: UpdateLeft[];
  reason?: string | null;
  result?: string | null;
  standing: number;
  started: number;
  total: number;
  undone?: number | null;
}

export interface UpdateState {
  at: number;
  build: string;
  error?: string | null;
  state: Phase;
  step: string;
}

export type UpdateSubject = "item" | "topic";

export interface UpdateUndoIn {
  dry_run?: boolean;
}

export interface UpdateUndoOut {
  changes: UpdateCount[];
  dry_run: boolean;
  refused: UpdateRefusal[];
  undone: string[];
}

export type UpdateWaits = "other" | "usage" | "network" | "you";

export type UsageFrom = "pool" | "proxy" | "sign_in";

export interface UsageView {
  engines: EngineUsage[];
  off?: boolean;
}

export interface WaitView {
  after_item?: number | null;
  due: boolean;
  not_before?: number | null;
  text: string;
}

export interface WarmupRow {
  cache_read: number;
  id: number;
  input: number;
  ok: boolean;
  output: number;
  reason?: string | null;
  session_id: string;
  thread_id: number;
  topic_id: number;
  ts: number;
}

export interface WeeklyReport {
  archive: number;
  merges: number;
  new_folders: number;
  run_id?: number | null;
  worker_run?: number | null;
}

export interface WorkerMeta {
  cache_expires_at?: number | null;
  cache_until?: number | null;
  cache_warm: boolean;
  ctx_pct?: number | null;
  ctx_size: number;
  ctx_used: number;
  effort: string;
  model_id: string;
  model_name: string;
  source?: string;
  warm_unknown?: boolean;
  warm_until?: number | null;
}

export interface WorkerSnapshot {
  bg: number;
  hold: boolean;
  meta: WorkerMeta;
  state: string;
  turn: boolean;
}

export interface WriteRow {
  applied_id?: number | null;
  id: number;
  key_name: string;
  route: string;
  status: number;
  summary: string;
  ts: number;
}
