ALTER TABLE feature_flags
    ADD COLUMN kind TEXT NOT NULL DEFAULT 'boolean',
    ADD COLUMN value TEXT NOT NULL DEFAULT '';

ALTER TABLE feature_flags
    ADD CONSTRAINT feature_flags_kind_check CHECK (kind IN ('boolean', 'text'));
