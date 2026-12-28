ALTER TABLE items ADD COLUMN lane TEXT CHECK (lane IN ('soon'));
ALTER TABLE items ADD COLUMN ext_id TEXT;
