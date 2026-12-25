-- Every call to an AI model for this workspace: what was asked and what came
-- back, sealed with the workspace's own key (`ai_records` in core). The clear
-- columns say who, when, what for and how large, never what.
CREATE TABLE IF NOT EXISTS ai_call_records (
    id                UUID PRIMARY KEY,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- NULL: no person was present (a live eval).
    user_id           UUID,
    purpose           TEXT NOT NULL CHECK (length(purpose) BETWEEN 1 AND 32),
    run_id            UUID,
    conversation_id   UUID,
    model             TEXT NOT NULL CHECK (length(model) <= 200),
    -- ASKED until the call ends; one that stays ASKED never finished.
    status            TEXT NOT NULL DEFAULT 'ASKED'
                      CHECK (status IN ('ASKED', 'ANSWERED', 'FAILED', 'BLOCKED')),
    request_sealed    BYTEA NOT NULL,
    request_nonce     BYTEA NOT NULL,
    request_bytes     BIGINT NOT NULL CHECK (request_bytes >= 0),
    answer_sealed     BYTEA,
    answer_nonce      BYTEA,
    answer_bytes      BIGINT CHECK (answer_bytes IS NULL OR answer_bytes >= 0),
    prompt_tokens     BIGINT NOT NULL DEFAULT 0 CHECK (prompt_tokens >= 0),
    completion_tokens BIGINT NOT NULL DEFAULT 0 CHECK (completion_tokens >= 0),
    finished_at       TIMESTAMPTZ,
    CHECK ((answer_sealed IS NULL) = (answer_nonce IS NULL)),
    CHECK ((status = 'ASKED') = (finished_at IS NULL))
);
CREATE INDEX IF NOT EXISTS ai_call_records_created_idx
    ON ai_call_records (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS ai_call_records_user_idx
    ON ai_call_records (user_id, created_at DESC, id DESC);

-- A record is finished once and never rewritten; only the purge removes it.
CREATE OR REPLACE FUNCTION ai_call_records_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        IF current_setting('ledgermind.ai_record_purge', true) IS DISTINCT FROM 'on' THEN
            RAISE EXCEPTION 'ai_call_records are removed only by the purge';
        END IF;
        RETURN OLD;
    END IF;
    IF OLD.status <> 'ASKED'
        OR NEW.status = 'ASKED'
        OR NEW.id <> OLD.id
        OR NEW.created_at <> OLD.created_at
        OR NEW.user_id IS DISTINCT FROM OLD.user_id
        OR NEW.request_sealed <> OLD.request_sealed
        OR NEW.request_nonce <> OLD.request_nonce
        OR NEW.request_bytes <> OLD.request_bytes
        OR NEW.purpose <> OLD.purpose
        OR NEW.model <> OLD.model THEN
        RAISE EXCEPTION 'an ai_call_record is written once';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS ai_call_records_guard ON ai_call_records;
CREATE TRIGGER ai_call_records_guard
    BEFORE UPDATE OR DELETE ON ai_call_records
    FOR EACH ROW EXECUTE FUNCTION ai_call_records_guard();

-- Who looked at, exported, reported or removed records. Append-only.
CREATE TABLE IF NOT EXISTS ai_record_events (
    id         UUID PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    actor_kind TEXT NOT NULL CHECK (actor_kind IN ('PERSON', 'OPERATOR', 'SYSTEM')),
    actor_id   UUID,
    action     TEXT NOT NULL CHECK (action IN (
        'VIEWED', 'EXPORTED', 'REPORTED', 'RETENTION_CHANGED', 'PURGED', 'OPERATOR_OPENED')),
    record_id  UUID,
    detail     JSONB NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX IF NOT EXISTS ai_record_events_created_idx
    ON ai_record_events (created_at DESC, id DESC);
CREATE OR REPLACE FUNCTION ai_record_events_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS ai_record_events_append_only ON ai_record_events;
CREATE TRIGGER ai_record_events_append_only
    BEFORE UPDATE OR DELETE ON ai_record_events
    FOR EACH ROW EXECUTE FUNCTION ai_record_events_append_only();

-- One row: how long this workspace keeps its records (NULL: the platform's
-- period) and when they were last purged.
CREATE TABLE IF NOT EXISTS ai_record_policy (
    single         BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (single),
    retention_days INTEGER CHECK (retention_days IS NULL OR retention_days BETWEEN 1 AND 36500),
    updated_by     UUID,
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_purge_at  TIMESTAMPTZ
);
INSERT INTO ai_record_policy (single) VALUES (TRUE) ON CONFLICT (single) DO NOTHING;
