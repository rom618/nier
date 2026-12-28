CREATE TABLE phones (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  key_hash TEXT NOT NULL UNIQUE,
  rights TEXT NOT NULL CHECK (rights IN ('phone', 'full')),
  created INTEGER NOT NULL,
  last_seen INTEGER NOT NULL
);
