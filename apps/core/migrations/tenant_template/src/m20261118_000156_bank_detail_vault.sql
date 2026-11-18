-- Bank-detail vault (usable-core decision 1). A beneficiary holds a masked
-- display and an opaque `secret_ref`; the sealed account details live here.
-- The raw number never enters the v2 command pipeline: it is sealed
-- (AES-256-GCM, key outside the database) by the vault route and only the
-- ciphertext is stored. The ciphertext is bound to (entity_id, secret_ref) as
-- associated data, so a row copied elsewhere fails authentication.
--
-- Append-only except for retiring a reference: ciphertext, nonce, display and
-- ownership never change, and rows are never deleted.
CREATE TABLE IF NOT EXISTS bank_detail_secrets (
 secret_ref TEXT PRIMARY KEY CHECK (secret_ref ~ '^bds_[0-9a-f]{32}$'),
 entity_id UUID NOT NULL REFERENCES legal_entity_profile(entity_id),
 ciphertext BYTEA NOT NULL CHECK (octet_length(ciphertext) > 16),
 nonce BYTEA NOT NULL CHECK (octet_length(nonce) = 12),
 account_display TEXT NOT NULL CHECK (position('*' IN account_display) > 0 AND length(account_display) <= 63),
 created_by UUID NOT NULL,
 created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
 retired_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS bank_detail_secrets_entity_idx
 ON bank_detail_secrets (entity_id, created_at DESC);
CREATE OR REPLACE FUNCTION guard_bank_detail_secret_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_OP = 'UPDATE'
    AND NEW.secret_ref = OLD.secret_ref
    AND NEW.entity_id = OLD.entity_id
    AND NEW.ciphertext = OLD.ciphertext
    AND NEW.nonce = OLD.nonce
    AND NEW.account_display = OLD.account_display
    AND NEW.created_by = OLD.created_by
    AND NEW.created_at = OLD.created_at
    AND OLD.retired_at IS NULL AND NEW.retired_at IS NOT NULL THEN
  RETURN NEW;
 END IF;
 RAISE EXCEPTION 'bank_detail_secrets are append-only (a reference can only be retired)';
END; $$;
CREATE TRIGGER bank_detail_secrets_guard BEFORE UPDATE OR DELETE ON bank_detail_secrets
 FOR EACH ROW EXECUTE FUNCTION guard_bank_detail_secret_mutation();
CREATE TRIGGER bank_detail_secrets_no_truncate BEFORE TRUNCATE ON bank_detail_secrets
 FOR EACH STATEMENT EXECUTE FUNCTION guard_bank_detail_secret_mutation();
