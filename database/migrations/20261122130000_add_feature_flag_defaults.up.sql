ALTER TABLE feature_flags
    ADD COLUMN default_value TEXT NOT NULL DEFAULT '';

UPDATE feature_flags
SET default_value = value
WHERE kind = 'text';
