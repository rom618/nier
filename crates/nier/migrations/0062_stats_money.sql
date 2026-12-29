CREATE TABLE file_usage (
  transcript_id INTEGER NOT NULL REFERENCES transcripts(id),
  slot INTEGER NOT NULL,
  model TEXT NOT NULL,
  input INTEGER NOT NULL,
  cache_write INTEGER NOT NULL,
  cache_read INTEGER NOT NULL,
  output INTEGER NOT NULL,
  PRIMARY KEY (transcript_id, slot, model)
);
CREATE INDEX file_usage_slot ON file_usage(slot);
ALTER TABLE transcripts ADD COLUMN usage_offset INTEGER NOT NULL DEFAULT 0;
ALTER TABLE transcripts ADD COLUMN usage_last TEXT NOT NULL DEFAULT '';
ALTER TABLE transcripts ADD COLUMN usage_model TEXT NOT NULL DEFAULT '';
CREATE TABLE limit_steps (
  engine TEXT NOT NULL,
  window_end INTEGER NOT NULL,
  used_pct REAL NOT NULL,
  at INTEGER NOT NULL,
  base INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (engine, window_end, used_pct)
);
CREATE TABLE plan_prices (
  engine TEXT PRIMARY KEY,
  price REAL NOT NULL,
  currency TEXT NOT NULL,
  updated INTEGER NOT NULL
);
CREATE TABLE engine_costs (
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  session_id TEXT NOT NULL,
  slot INTEGER NOT NULL,
  usd REAL NOT NULL,
  PRIMARY KEY (session_id, slot)
);
CREATE INDEX engine_costs_slot ON engine_costs(slot);
CREATE TABLE engine_cost_last (session_id TEXT PRIMARY KEY, usd REAL, at INTEGER NOT NULL);
INSERT INTO engine_cost_last (session_id, at) SELECT DISTINCT session_id, 0 FROM workers WHERE session_id IS NOT NULL;
