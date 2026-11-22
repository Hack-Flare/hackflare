ALTER TABLE feature_flags
    DROP CONSTRAINT feature_flags_kind_check,
    DROP COLUMN value,
    DROP COLUMN kind;
