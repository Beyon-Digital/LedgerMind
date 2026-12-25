-- Calls made through the hosted AI relay. They name no workspace, so they are
-- kept under the account that made them, sealed with that account's key. The
-- same shape and rules as `ai_call_records` in a workspace.
CREATE TABLE IF NOT EXISTS global_catalog.relay_call_records (
    id                UUID PRIMARY KEY,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    user_id           UUID NOT NULL,
    purpose           TEXT NOT NULL CHECK (length(purpose) BETWEEN 1 AND 32),
    run_id            UUID,
    conversation_id   UUID,
    model             TEXT NOT NULL CHECK (length(model) <= 200),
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
CREATE INDEX IF NOT EXISTS relay_call_records_created_idx
    ON global_catalog.relay_call_records (created_at);
CREATE INDEX IF NOT EXISTS relay_call_records_user_idx
    ON global_catalog.relay_call_records (user_id, created_at DESC, id DESC);

CREATE OR REPLACE FUNCTION global_catalog.relay_call_records_guard()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        IF current_setting('ledgermind.ai_record_purge', true) IS DISTINCT FROM 'on' THEN
            RAISE EXCEPTION 'relay_call_records are removed only by the purge';
        END IF;
        RETURN OLD;
    END IF;
    IF OLD.status <> 'ASKED'
        OR NEW.status = 'ASKED'
        OR NEW.id <> OLD.id
        OR NEW.created_at <> OLD.created_at
        OR NEW.user_id <> OLD.user_id
        OR NEW.request_sealed <> OLD.request_sealed
        OR NEW.request_nonce <> OLD.request_nonce
        OR NEW.request_bytes <> OLD.request_bytes
        OR NEW.purpose <> OLD.purpose
        OR NEW.model <> OLD.model THEN
        RAISE EXCEPTION 'a relay_call_record is written once';
    END IF;
    RETURN NEW;
END; $$;
DROP TRIGGER IF EXISTS relay_call_records_guard ON global_catalog.relay_call_records;
CREATE TRIGGER relay_call_records_guard
    BEFORE UPDATE OR DELETE ON global_catalog.relay_call_records
    FOR EACH ROW EXECUTE FUNCTION global_catalog.relay_call_records_guard();

-- One row, so one worker at a time purges the table above.
CREATE TABLE IF NOT EXISTS global_catalog.relay_record_purge (
    single        BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (single),
    last_purge_at TIMESTAMPTZ
);
INSERT INTO global_catalog.relay_record_purge (single) VALUES (TRUE)
    ON CONFLICT (single) DO NOTHING;
