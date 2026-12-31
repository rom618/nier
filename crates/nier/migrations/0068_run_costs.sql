CREATE TABLE agent_run_tokens (run_id INTEGER PRIMARY KEY REFERENCES agent_runs(id) ON DELETE CASCADE, token_hash TEXT NOT NULL UNIQUE);
INSERT OR IGNORE INTO engine_cost_last (session_id, at) SELECT session_id, 0 FROM agent_runs WHERE session_id IS NOT NULL;
