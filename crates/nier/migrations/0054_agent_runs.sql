CREATE TABLE agent_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  parent_run INTEGER REFERENCES agent_runs(id),
  depth INTEGER NOT NULL,
  engine TEXT NOT NULL,
  model TEXT NOT NULL CHECK (model <> ''),
  effort TEXT,
  reported_model TEXT CHECK (reported_model <> ''),
  title TEXT NOT NULL,
  prompt TEXT NOT NULL,
  cwd TEXT NOT NULL,
  access TEXT NOT NULL CHECK (access IN ('read', 'work', 'full')),
  network INTEGER NOT NULL,
  agreed_words TEXT,
  state TEXT NOT NULL CHECK (state IN ('queued', 'running', 'done', 'failed', 'stopped')),
  fail_kind TEXT,
  fail_text TEXT,
  wait_text TEXT,
  session_id TEXT,
  created INTEGER NOT NULL,
  started INTEGER,
  ended INTEGER,
  given_at INTEGER
);
CREATE INDEX agent_runs_thread ON agent_runs(thread_id);
CREATE INDEX agent_runs_live ON agent_runs(state) WHERE state IN ('queued', 'running');
CREATE TABLE agent_run_events (
  run_id INTEGER NOT NULL REFERENCES agent_runs(id),
  seq INTEGER NOT NULL,
  ts INTEGER NOT NULL,
  source_uuid TEXT,
  kind_json TEXT NOT NULL,
  PRIMARY KEY (run_id, seq),
  UNIQUE (run_id, source_uuid)
);
