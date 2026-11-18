-- Core-side denylist for canonical access tokens (global catalog).
--
-- Access tokens are verified statelessly (signature, iss, aud, exp), so a token
-- revoked at the auth service or through logout would otherwise stay usable
-- until it expires. Core records the token's `jti` (kind JTI) and its
-- `session_id` (kind SESSION) here and checks the table on every request that
-- accepts an external bearer. Rows are only meaningful until `expires_at`
-- (the token's own exp for JTI, a short grace window for SESSION) and are
-- pruned opportunistically by the revoke endpoint.
--
-- Only identifiers are stored, never tokens. Re-runnable (IF NOT EXISTS);
-- creates a new table only.
CREATE TABLE IF NOT EXISTS global_catalog.revoked_access_tokens (
    kind TEXT NOT NULL CHECK (kind IN ('JTI', 'SESSION')),
    value TEXT NOT NULL CHECK (length(value) BETWEEN 1 AND 128),
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_by TEXT NOT NULL,
    PRIMARY KEY (kind, value)
);

CREATE INDEX IF NOT EXISTS ix_revoked_access_tokens_expires_at
    ON global_catalog.revoked_access_tokens (expires_at);
