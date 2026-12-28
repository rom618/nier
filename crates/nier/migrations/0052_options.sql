-- grp '' is the start-up form; an option of a list (rules of a source) is kept under the list's name.
-- A NULL ticked means nobody answered: the state is read from this computer each time.
CREATE TABLE options (
    grp TEXT NOT NULL,
    id TEXT NOT NULL,
    shown INTEGER NOT NULL DEFAULT 0,
    ticked INTEGER,
    value TEXT,
    PRIMARY KEY (grp, id)
);

-- Only this moment tells an install that was there before the options from a new one.
INSERT INTO options (grp, id, value) SELECT '_install', 'state', CASE WHEN EXISTS (SELECT 1 FROM topics) THEN 'existing' ELSE 'new' END;
