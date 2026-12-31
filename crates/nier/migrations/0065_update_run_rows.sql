CREATE TABLE update_run_rows (
  run_id INTEGER NOT NULL REFERENCES update_runs(id),
  subject TEXT NOT NULL CHECK (subject IN ('item','topic')),
  subject_id INTEGER NOT NULL,
  PRIMARY KEY (run_id, subject, subject_id)
);
