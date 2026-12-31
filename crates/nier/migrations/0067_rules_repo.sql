-- The one rules repository, and the last rules read from it: they stay in use when it cannot be read.
CREATE TABLE rules_repo (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    address TEXT NOT NULL,
    content TEXT,
    read_at INTEGER,
    error TEXT
);
