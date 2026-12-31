CREATE TABLE listeners (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  name TEXT NOT NULL CHECK (name <> ''),
  source TEXT NOT NULL CHECK (source IN ('webhook', 'command', 'file')),
  target TEXT,
  every_min INTEGER CHECK (every_min IN (1, 5, 15, 60)),
  field TEXT,
  field_values TEXT,
  effect TEXT NOT NULL CHECK (effect IN ('prompt', 'command')),
  effect_text TEXT NOT NULL CHECK (effect_text <> ''),
  with_text INTEGER NOT NULL,
  made_by TEXT NOT NULL CHECK (made_by IN ('person', 'agent')),
  agreed_at INTEGER NOT NULL,
  created INTEGER NOT NULL,
  held_by TEXT CHECK (held_by IN ('person', 'agent')),
  held_at INTEGER,
  off_by TEXT CHECK (off_by IN ('person', 'agent')),
  hook_id TEXT UNIQUE,
  secret_no INTEGER NOT NULL DEFAULT 1,
  proof TEXT CHECK (proof IN ('given', 'pasted', 'address')),
  check_header TEXT,
  check_text TEXT,
  check_kind TEXT CHECK (check_kind IN ('plain', 'sha256', 'sha1', 'sha512', 'ed25519')),
  proof_seen TEXT,
  last_call INTEGER,
  last_call_note TEXT,
  seen TEXT,
  next_check INTEGER,
  last_check INTEGER,
  last_good INTEGER,
  fails INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  lost INTEGER NOT NULL DEFAULT 0,
  CHECK ((source = 'webhook') = (target IS NULL)),
  CHECK ((source = 'webhook') = (hook_id IS NOT NULL)),
  CHECK ((source = 'command') = (every_min IS NOT NULL)),
  CHECK ((field IS NULL) = (field_values IS NULL)),
  CHECK (field IS NULL OR source = 'webhook'),
  CHECK ((held_by IS NULL) = (held_at IS NULL)),
  CHECK ((source = 'webhook') = (proof IS NOT NULL)),
  CHECK ((check_header IS NULL) = (check_kind IS NULL)),
  CHECK ((check_text IS NULL) = (check_kind IS NULL OR check_kind = 'plain')),
  CHECK (check_kind IS NULL OR (proof IS NOT NULL AND proof <> 'address'))
);
CREATE INDEX listeners_thread ON listeners(thread_id);
CREATE INDEX listeners_next ON listeners(next_check) WHERE next_check IS NOT NULL;
CREATE TABLE listener_signals (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  listener_id INTEGER NOT NULL REFERENCES listeners(id) ON DELETE CASCADE,
  ts INTEGER NOT NULL,
  delivery TEXT,
  summary TEXT NOT NULL,
  body TEXT,
  state TEXT NOT NULL CHECK (state IN ('waiting', 'sending', 'sent', 'running', 'done', 'failed', 'read', 'unknown')),
  event_id INTEGER,
  acted_at INTEGER,
  exit_code INTEGER,
  result TEXT
);
CREATE INDEX listener_signals_of ON listener_signals(listener_id, id);
CREATE UNIQUE INDEX listener_signals_once ON listener_signals(listener_id, delivery) WHERE delivery IS NOT NULL;
CREATE INDEX listener_signals_open ON listener_signals(state) WHERE state IN ('waiting', 'sending', 'running');
CREATE TABLE listener_days (
  listener_id INTEGER NOT NULL REFERENCES listeners(id) ON DELETE CASCADE,
  day TEXT NOT NULL,
  signals INTEGER NOT NULL DEFAULT 0,
  prompts INTEGER NOT NULL DEFAULT 0,
  runs INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (listener_id, day)
);
CREATE TABLE hook_address (id INTEGER PRIMARY KEY CHECK (id = 1), url TEXT NOT NULL);
