-- The sign-in sessions core has seen, so an operator can end one. Core issues
-- no sessions: a row is written when a verified token names one, at most every
-- few minutes per process. Identifiers only, never a token.
CREATE TABLE IF NOT EXISTS global_catalog.account_sessions (
    session_id TEXT PRIMARY KEY CHECK (length(session_id) BETWEEN 1 AND 128),
    user_id UUID NOT NULL,
    client TEXT CHECK (client IS NULL OR length(client) <= 120),
    first_seen_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_at TIMESTAMPTZ,
    revoked_by TEXT
);
CREATE INDEX IF NOT EXISTS account_sessions_user_idx
    ON global_catalog.account_sessions (user_id, last_seen_at DESC);
