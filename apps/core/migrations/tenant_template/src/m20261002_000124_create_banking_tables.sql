-- Finance OS banking — per-tenant (handoff §12.1, §25 K01).
-- Applied with SET LOCAL search_path to the tenant schema; all names
-- intentionally unqualified and every statement idempotent.
--
-- Design contract:
--  * bank_accounts is the entity-scoped account model — one row per
--    declared bank account; `account_key` is the stable caller identity
--    (UNIQUE per entity). Raw account numbers never land here — only
--    `external_ref_masked` (masked display, §19.2 same rule as C01
--    beneficiary details). A CLOSED account never reopens.
--  * bank_imports is the staged import record — one row per
--    (entity, account, source_sha256). Re-staging the same source under
--    a different command key resolves to the SAME row (the UNIQUE is
--    the linearization point); the row keeps raw content, the pinned
--    parser (name+version), the caller-declared mapping, the parse
--    assumptions and the unmapped-column list, plus the evidence id.
--    Identity columns (entity/account/sha/content/parser/mapping) are
--    frozen by trigger — a later lifecycle update may only move
--    status/stats/assumptions/commands.
--  * bank_import_rows is the staged row set — one row per
--    (import_id, row_index), status PARSED|MALFORMED|COMMITTED|
--    DUPLICATE. MALFORMED rows keep `raw` + `parse_error` forever:
--    malformed source data is visible, never silently dropped.
--    Committing a row flips status → COMMITTED and links bank_line_id;
--    a row whose source_row_key was claimed by an earlier import flips
--    to DUPLICATE instead. Rows are append-only.
--  * bank_statement_lines is the committed surface — one row per
--    (entity_id, source_row_key): the deterministic content-derived
--    identity (sha256 namespace truncation) makes re-import of the same
--    source a claim dedupe, never a second insert. `line_fingerprint`
--    groups equal-value rows (date+amount+currency+direction per
--    account); a fingerprint collision flags `ambiguous` on every
--    colliding line and raises a `bank.line.ambiguous` WorkItem — both
--    rows are preserved until adjudicated, never auto-merged. Lines are
--    append-only: updates may only flag `ambiguous` or move
--    `recon_status` (K02/K03's surface). Commit NEVER posts a journal —
--    import, matching, and posting are distinct stages (§12.3).
--  * No deletes, no destructive contraction.

-- ---------------------------------------------------------------------------
-- Guards (CREATE OR REPLACE + DROP TRIGGER IF EXISTS — re-appliable).
-- ---------------------------------------------------------------------------

-- Mutable identity rows: row_version steps +1, entity_id frozen.
CREATE OR REPLACE FUNCTION banking_row_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:%', TG_TABLE_NAME;
    END IF;
    IF NEW.entity_id IS DISTINCT FROM OLD.entity_id THEN
        RAISE EXCEPTION 'frozen_column_violation:entity_id:%', TG_TABLE_NAME;
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- Append-only violation (DELETE on a frozen table).
CREATE OR REPLACE FUNCTION banking_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END
$$ LANGUAGE plpgsql;

-- bank_accounts: identity frozen; status may only move ACTIVE → CLOSED.
CREATE OR REPLACE FUNCTION banking_account_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:bank_accounts';
    END IF;
    IF NEW.bank_account_id IS DISTINCT FROM OLD.bank_account_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.account_key IS DISTINCT FROM OLD.account_key
       OR NEW.currency IS DISTINCT FROM OLD.currency
       OR NEW.external_ref_masked IS DISTINCT FROM OLD.external_ref_masked
       OR NEW.connector IS DISTINCT FROM OLD.connector
       OR NEW.opened_command_id IS DISTINCT FROM OLD.opened_command_id
       OR NEW.opened_at IS DISTINCT FROM OLD.opened_at THEN
        RAISE EXCEPTION 'frozen_column_violation:bank_accounts';
    END IF;
    IF OLD.status = 'CLOSED' AND NEW.status IS DISTINCT FROM 'CLOSED' THEN
        RAISE EXCEPTION 'account_reopen_violation:bank_accounts';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:bank_accounts';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- bank_imports: source identity frozen; lifecycle/status/stats may move.
CREATE OR REPLACE FUNCTION banking_import_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:bank_imports';
    END IF;
    IF NEW.import_id IS DISTINCT FROM OLD.import_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.bank_account_id IS DISTINCT FROM OLD.bank_account_id
       OR NEW.source_kind IS DISTINCT FROM OLD.source_kind
       OR NEW.source_sha256 IS DISTINCT FROM OLD.source_sha256
       OR NEW.content IS DISTINCT FROM OLD.content
       OR NEW.content_bytes IS DISTINCT FROM OLD.content_bytes
       OR NEW.parser_name IS DISTINCT FROM OLD.parser_name
       OR NEW.parser_version IS DISTINCT FROM OLD.parser_version
       OR NEW.mapping IS DISTINCT FROM OLD.mapping
       OR NEW.staged_command_id IS DISTINCT FROM OLD.staged_command_id
       OR NEW.staged_at IS DISTINCT FROM OLD.staged_at THEN
        RAISE EXCEPTION 'frozen_column_violation:bank_imports';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:bank_imports';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- bank_import_rows: append-only; update may only move
-- status/parse_error/bank_line_id (PARSED→COMMITTED|DUPLICATE).
CREATE OR REPLACE FUNCTION banking_staged_row_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:bank_import_rows';
    END IF;
    IF NEW.staged_row_id IS DISTINCT FROM OLD.staged_row_id
       OR NEW.import_id IS DISTINCT FROM OLD.import_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.bank_account_id IS DISTINCT FROM OLD.bank_account_id
       OR NEW.row_index IS DISTINCT FROM OLD.row_index
       OR NEW.source_row_key IS DISTINCT FROM OLD.source_row_key
       OR NEW.provider_ref IS DISTINCT FROM OLD.provider_ref
       OR NEW.line_fingerprint IS DISTINCT FROM OLD.line_fingerprint
       OR NEW.booking_date IS DISTINCT FROM OLD.booking_date
       OR NEW.value_date IS DISTINCT FROM OLD.value_date
       OR NEW.amount IS DISTINCT FROM OLD.amount
       OR NEW.currency IS DISTINCT FROM OLD.currency
       OR NEW.direction IS DISTINCT FROM OLD.direction
       OR NEW.description IS DISTINCT FROM OLD.description
       OR NEW.reference IS DISTINCT FROM OLD.reference
       OR NEW.payee IS DISTINCT FROM OLD.payee
       OR NEW.raw IS DISTINCT FROM OLD.raw
       OR NEW.staged_at IS DISTINCT FROM OLD.staged_at THEN
        RAISE EXCEPTION 'frozen_column_violation:bank_import_rows';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:bank_import_rows';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- bank_statement_lines: committed surface is frozen; only the review
-- flags (ambiguous) and the reconciliation state may move — both rows of
-- an equal-value collision are preserved, never deleted.
CREATE OR REPLACE FUNCTION banking_line_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:bank_statement_lines';
    END IF;
    IF NEW.bank_line_id IS DISTINCT FROM OLD.bank_line_id
       OR NEW.import_id IS DISTINCT FROM OLD.import_id
       OR NEW.staged_row_id IS DISTINCT FROM OLD.staged_row_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.bank_account_id IS DISTINCT FROM OLD.bank_account_id
       OR NEW.source_row_key IS DISTINCT FROM OLD.source_row_key
       OR NEW.provider_ref IS DISTINCT FROM OLD.provider_ref
       OR NEW.line_fingerprint IS DISTINCT FROM OLD.line_fingerprint
       OR NEW.booking_date IS DISTINCT FROM OLD.booking_date
       OR NEW.value_date IS DISTINCT FROM OLD.value_date
       OR NEW.amount IS DISTINCT FROM OLD.amount
       OR NEW.currency IS DISTINCT FROM OLD.currency
       OR NEW.direction IS DISTINCT FROM OLD.direction
       OR NEW.description IS DISTINCT FROM OLD.description
       OR NEW.reference IS DISTINCT FROM OLD.reference
       OR NEW.payee IS DISTINCT FROM OLD.payee
       OR NEW.raw IS DISTINCT FROM OLD.raw
       OR NEW.commit_command_id IS DISTINCT FROM OLD.commit_command_id
       OR NEW.committed_at IS DISTINCT FROM OLD.committed_at THEN
        RAISE EXCEPTION 'frozen_column_violation:bank_statement_lines';
    END IF;
    -- ambiguous is a one-way flag: once flagged it stays flagged until a
    -- human adjudicates (K02 owns the adjudication transition).
    IF NEW.ambiguous IS DISTINCT FROM OLD.ambiguous AND OLD.ambiguous THEN
        RAISE EXCEPTION 'ambiguous_clear_violation:bank_statement_lines';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:bank_statement_lines';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- ---------------------------------------------------------------------------
-- Bank accounts (§12.1: entity-scoped account model; C01 party link).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS bank_accounts (
    bank_account_id    UUID PRIMARY KEY,
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    party_id           UUID REFERENCES parties (party_id),
    account_key        VARCHAR(128) NOT NULL,
    display_name       VARCHAR(255) NOT NULL,
    institution        VARCHAR(255),
    currency           CHAR(3)      NOT NULL,
    external_ref_masked VARCHAR(64) NOT NULL,
    connector          VARCHAR(16)  NOT NULL,
    posting_role       VARCHAR(16)  NOT NULL,
    ledger_account_id  UUID,
    clearing_account_id UUID,
    status             VARCHAR(16)  NOT NULL DEFAULT 'ACTIVE',
    opened_command_id  UUID NOT NULL,
    opened_by_kind     VARCHAR(24)  NOT NULL,
    opened_by_id       UUID NOT NULL,
    opened_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    closed_at          TIMESTAMPTZ,
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version        BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, account_key),
    CHECK (connector IN ('CSV', 'OFX', 'QFX', 'MANUAL')),
    CHECK (posting_role IN ('LEDGER', 'CLEARING')),
    CHECK (status IN ('ACTIVE', 'CLOSED')),
    CHECK (closed_at IS NULL OR closed_at >= opened_at),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_bank_accounts_status
    ON bank_accounts (entity_id, status, bank_account_id);
CREATE INDEX IF NOT EXISTS idx_bank_accounts_party
    ON bank_accounts (party_id) WHERE party_id IS NOT NULL;

DROP TRIGGER IF EXISTS bank_accounts_guard ON bank_accounts;
CREATE TRIGGER bank_accounts_guard BEFORE UPDATE OR DELETE ON bank_accounts
    FOR EACH ROW EXECUTE FUNCTION banking_account_guard();

-- ---------------------------------------------------------------------------
-- Staged imports (raw source + parser pin + mapping + provenance).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS bank_imports (
    import_id          UUID PRIMARY KEY,
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    bank_account_id    UUID NOT NULL REFERENCES bank_accounts (bank_account_id),
    source_kind        VARCHAR(8) NOT NULL,
    source_name        VARCHAR(255) NOT NULL,
    source_sha256      CHAR(64) NOT NULL,
    content            BYTEA NOT NULL,
    content_bytes      BIGINT NOT NULL,
    parser_name        VARCHAR(64) NOT NULL,
    parser_version     INTEGER NOT NULL,
    mapping            JSONB NOT NULL,
    status             VARCHAR(16) NOT NULL DEFAULT 'STAGED',
    stats              JSONB NOT NULL DEFAULT '{}'::jsonb,
    assumptions        JSONB NOT NULL DEFAULT '[]'::jsonb,
    unmapped_fields    JSONB NOT NULL DEFAULT '[]'::jsonb,
    evidence_id        UUID,
    staged_command_id  UUID NOT NULL,
    parsed_command_id  UUID,
    committed_command_id UUID,
    staged_by_kind     VARCHAR(24) NOT NULL,
    staged_by_id       UUID NOT NULL,
    staged_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    parsed_at          TIMESTAMPTZ,
    committed_at       TIMESTAMPTZ,
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version        BIGINT NOT NULL DEFAULT 1,
    -- The re-import claim: same source bytes to the same account resolve
    -- to this row — idempotency lives here, not in the parser.
    UNIQUE (entity_id, bank_account_id, source_sha256),
    CHECK (source_kind IN ('CSV', 'OFX', 'QFX')),
    CHECK (status IN ('STAGED', 'PARSED', 'COMMITTED', 'FAILED')),
    CHECK (content_bytes > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_bank_imports_account
    ON bank_imports (entity_id, bank_account_id, status, import_id);

DROP TRIGGER IF EXISTS bank_imports_guard ON bank_imports;
CREATE TRIGGER bank_imports_guard BEFORE UPDATE OR DELETE ON bank_imports
    FOR EACH ROW EXECUTE FUNCTION banking_import_guard();

-- ---------------------------------------------------------------------------
-- Staged rows (per-import parse output; malformed rows stay visible).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS bank_import_rows (
    staged_row_id   UUID PRIMARY KEY,
    import_id       UUID NOT NULL REFERENCES bank_imports (import_id),
    entity_id       UUID NOT NULL,
    bank_account_id UUID NOT NULL,
    row_index       INTEGER NOT NULL,
    source_row_key  CHAR(64) NOT NULL,
    provider_ref    VARCHAR(255),
    line_fingerprint CHAR(64),
    booking_date    DATE,
    value_date      DATE,
    amount          NUMERIC(28,4),
    currency        CHAR(3),
    direction       VARCHAR(8),
    description     TEXT,
    reference       VARCHAR(255),
    payee           VARCHAR(255),
    raw             JSONB NOT NULL,
    status          VARCHAR(16) NOT NULL,
    parse_error     TEXT,
    bank_line_id    UUID,
    staged_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version     BIGINT NOT NULL DEFAULT 1,
    -- The staged-row claim: re-parsing the same import rewrites nothing —
    -- (import_id, row_index) is the at-least-once dedupe point.
    UNIQUE (import_id, row_index),
    CHECK (status IN ('PARSED', 'MALFORMED', 'COMMITTED', 'DUPLICATE')),
    CHECK (row_index >= 0),
    CHECK (direction IS NULL OR direction IN ('DEBIT', 'CREDIT')),
    CHECK (status <> 'PARSED' OR line_fingerprint IS NOT NULL),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_bank_import_rows_key
    ON bank_import_rows (entity_id, source_row_key);
CREATE INDEX IF NOT EXISTS idx_bank_import_rows_status
    ON bank_import_rows (import_id, status, row_index);

DROP TRIGGER IF EXISTS bank_import_rows_guard ON bank_import_rows;
CREATE TRIGGER bank_import_rows_guard BEFORE UPDATE OR DELETE ON bank_import_rows
    FOR EACH ROW EXECUTE FUNCTION banking_staged_row_guard();

-- ---------------------------------------------------------------------------
-- Committed bank statement lines (the reconciliation queue's input).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS bank_statement_lines (
    bank_line_id    UUID PRIMARY KEY,
    import_id       UUID NOT NULL REFERENCES bank_imports (import_id),
    staged_row_id   UUID NOT NULL UNIQUE REFERENCES bank_import_rows (staged_row_id),
    entity_id       UUID NOT NULL,
    bank_account_id UUID NOT NULL REFERENCES bank_accounts (bank_account_id),
    -- Content-derived source identity — sha256(ns | entity:account:
    -- provider:{ref} | file:{sha}:{index}). The UNIQUE is the import
    -- dedupe claim; it is the ONLY dedupe applied at commit.
    source_row_key  CHAR(64) NOT NULL,
    provider_ref    VARCHAR(255),
    -- Equal-value group key: sha256(ns | entity:account:date:amount:
    -- currency:direction). A collision across different source_row_keys
    -- flags every line in the group ambiguous — preserved for review.
    line_fingerprint CHAR(64) NOT NULL,
    booking_date    DATE NOT NULL,
    value_date      DATE,
    amount          NUMERIC(28,4) NOT NULL,
    currency        CHAR(3) NOT NULL,
    direction       VARCHAR(8) NOT NULL,
    description     TEXT,
    reference       VARCHAR(255),
    payee           VARCHAR(255),
    raw             JSONB NOT NULL,
    ambiguous       BOOLEAN NOT NULL DEFAULT FALSE,
    recon_status    VARCHAR(16) NOT NULL DEFAULT 'QUEUED',
    commit_command_id UUID NOT NULL,
    committed_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version     BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, source_row_key),
    CHECK (direction IN ('DEBIT', 'CREDIT')),
    CHECK (recon_status IN ('QUEUED', 'MATCHED', 'EXCLUDED', 'IGNORED')),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_bank_lines_fingerprint
    ON bank_statement_lines (entity_id, bank_account_id, line_fingerprint);
CREATE INDEX IF NOT EXISTS idx_bank_lines_account_date
    ON bank_statement_lines (entity_id, bank_account_id, booking_date);
CREATE INDEX IF NOT EXISTS idx_bank_lines_recon
    ON bank_statement_lines (entity_id, recon_status) WHERE recon_status = 'QUEUED';

DROP TRIGGER IF EXISTS bank_statement_lines_guard ON bank_statement_lines;
CREATE TRIGGER bank_statement_lines_guard BEFORE UPDATE OR DELETE ON bank_statement_lines
    FOR EACH ROW EXECUTE FUNCTION banking_line_guard();
