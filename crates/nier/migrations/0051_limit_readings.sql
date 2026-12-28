CREATE TABLE limit_readings (
  engine TEXT NOT NULL,
  window_key TEXT NOT NULL,
  used_pct REAL NOT NULL,
  resets_at INTEGER,
  read_at INTEGER NOT NULL,
  PRIMARY KEY (engine, window_key)
);
