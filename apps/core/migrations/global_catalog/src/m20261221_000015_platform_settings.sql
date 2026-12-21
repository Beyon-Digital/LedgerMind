-- Settings a platform administrator changes at run time. Secrets are stored
-- only as AES-256-GCM ciphertext bound to their key; an absent row means the
-- process environment applies.
CREATE TABLE IF NOT EXISTS global_catalog.platform_settings (
    key TEXT PRIMARY KEY CHECK (char_length(key) BETWEEN 1 AND 63),
    value JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(value) = 'object'),
    secret_ciphertext BYTEA,
    secret_nonce BYTEA,
    secret_hint TEXT,
    updated_by TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((secret_ciphertext IS NULL) = (secret_nonce IS NULL))
);
