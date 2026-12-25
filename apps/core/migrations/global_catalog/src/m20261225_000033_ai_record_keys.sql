-- One data key per workspace, and per account for relayed calls, sealed with
-- the platform's master key. AI records are sealed with the data key, so
-- rotating the master key re-seals these rows only, and removing a row makes
-- that workspace's records unreadable for good.
CREATE TABLE IF NOT EXISTS global_catalog.ai_record_keys (
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('WORKSPACE', 'ACCOUNT')),
    scope_id   UUID NOT NULL,
    ciphertext BYTEA NOT NULL,
    nonce      BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (scope_kind, scope_id)
);
