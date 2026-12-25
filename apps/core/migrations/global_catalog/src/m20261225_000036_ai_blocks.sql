-- People an operator has stopped from using AI. Everything else they may do in
-- LedgerMind is untouched. The operators' audit log keeps the history.
CREATE TABLE IF NOT EXISTS global_catalog.ai_blocks (
    user_id    UUID PRIMARY KEY,
    blocked_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    blocked_by TEXT NOT NULL,
    reason     TEXT NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500)
);
