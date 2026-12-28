CREATE TABLE topic_roles (
  role TEXT PRIMARY KEY,
  topic_id INTEGER NOT NULL UNIQUE REFERENCES topics(id)
);
CREATE TABLE update_prompts (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('unneeded','offered','later','accepted','running','done','failed','skipped','replaced')),
  seen INTEGER NOT NULL,
  found INTEGER NOT NULL DEFAULT 0,
  thread_id INTEGER REFERENCES threads(id),
  item_id INTEGER REFERENCES items(id),
  words TEXT
);
CREATE TABLE update_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  prompt_id TEXT NOT NULL REFERENCES update_prompts(id),
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  started INTEGER NOT NULL,
  ended INTEGER,
  result TEXT CHECK (result IN ('done','failed','stopped')),
  reason TEXT,
  tries INTEGER NOT NULL DEFAULT 0,
  checked_event INTEGER,
  undone INTEGER
);
CREATE UNIQUE INDEX update_runs_one ON update_runs((1)) WHERE ended IS NULL;
CREATE TABLE update_reviewed (
  prompt_id TEXT NOT NULL REFERENCES update_prompts(id),
  subject TEXT NOT NULL CHECK (subject IN ('item','topic')),
  subject_id INTEGER NOT NULL,
  reason TEXT NOT NULL,
  run_id INTEGER NOT NULL REFERENCES update_runs(id),
  at INTEGER NOT NULL,
  PRIMARY KEY (prompt_id, subject, subject_id)
);
