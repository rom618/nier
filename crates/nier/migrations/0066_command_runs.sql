CREATE TABLE command_runs (
  id TEXT PRIMARY KEY,
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  program TEXT NOT NULL,
  words_hash TEXT NOT NULL,
  folder TEXT NOT NULL,
  queued INTEGER NOT NULL,
  started INTEGER NOT NULL,
  ended INTEGER,
  result TEXT NOT NULL CHECK (result IN ('done', 'cancelled', 'lost')),
  exit_code INTEGER,
  cpu_ms INTEGER,
  peak INTEGER,
  peak_full INTEGER,
  read_bytes INTEGER,
  written_bytes INTEGER,
  left_behind INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX command_runs_thread ON command_runs(thread_id, started);
CREATE INDEX command_runs_started ON command_runs(started);

CREATE TABLE command_days (
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  day TEXT NOT NULL,
  commands INTEGER NOT NULL,
  cpu_ms INTEGER NOT NULL,
  PRIMARY KEY (thread_id, day)
);
