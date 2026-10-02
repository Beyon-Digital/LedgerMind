-- Finance OS migration operator — per-tenant ledger + classification map +
-- parity reports (handoff §18). Applied with SET LOCAL search_path to the
-- tenant schema; all names intentionally unqualified and idempotent.
--
-- Design contract:
--  * migration_operations is the durable operation ledger (P03 resume
--    pattern: state + completed_steps + explicit version).
--  * migration_event_map is the deterministic classification ledger —
--    one row per retained source event, written atomically with the book
--    projection it explains, so an interrupted batch leaves NO partial or
--    duplicated postings (§18.2 deterministic mapped ids).
--  * migration_parity_reports is the gate record — activation flips only
--    while the latest report is PASS.
--  * Nothing here is ever destructively contracted: no DROP of populated
--    tables, no TRUNCATE of live projections, no delete of posted rows.

CREATE TABLE IF NOT EXISTS migration_operations (
    operation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    kind VARCHAR(31) NOT NULL,
    migration_key VARCHAR(63) NOT NULL,
    state VARCHAR(15) NOT NULL DEFAULT 'PLANNED',
    resume_state VARCHAR(15),
    completed_steps TEXT[] NOT NULL DEFAULT '{}',
    book_id UUID,
    batch_size INTEGER NOT NULL,
    source_high_water BIGINT NOT NULL DEFAULT 0,
    plan_source_digest TEXT,
    source_cursor BIGINT NOT NULL DEFAULT 0,
    batches_completed BIGINT NOT NULL DEFAULT 0,
    driver_epoch BIGINT NOT NULL DEFAULT 0,
    processed_count BIGINT NOT NULL DEFAULT 0,
    mapped_count BIGINT NOT NULL DEFAULT 0,
    accounted_count BIGINT NOT NULL DEFAULT 0,
    unsupported_count BIGINT NOT NULL DEFAULT 0,
    needs_review_count BIGINT NOT NULL DEFAULT 0,
    latest_parity_report_id UUID,
    latest_parity_state VARCHAR(7),
    replay_principal_id UUID,
    activated_command_id UUID,
    failure_code VARCHAR(63),
    failure_reason TEXT,
    activated_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, kind, migration_key),
    CHECK (kind <> ''),
    CHECK (migration_key <> ''),
    CHECK (batch_size > 0),
    CHECK (state IN (
        'PLANNED', 'EXPANDED', 'BACKFILLING', 'BACKFILLED',
        'VERIFIED', 'ACTIVATED', 'FAILED', 'ROLLED_BACK')),
    CHECK (resume_state IS NULL OR resume_state IN (
        'PLANNED', 'EXPANDED', 'BACKFILLING', 'BACKFILLED',
        'VERIFIED', 'ACTIVATED', 'FAILED', 'ROLLED_BACK'))
);
CREATE INDEX IF NOT EXISTS idx_migration_operations_entity
    ON migration_operations (entity_id, state);

CREATE TABLE IF NOT EXISTS migration_event_map (
    source_event_id UUID PRIMARY KEY,
    operation_id UUID NOT NULL
        REFERENCES migration_operations (operation_id),
    disposition VARCHAR(15) NOT NULL,
    journal_id UUID,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    mapped_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (disposition IN
        ('MAPPED', 'ACCOUNTED', 'UNSUPPORTED', 'NEEDS_REVIEW')),
    CHECK (disposition <> 'MAPPED' OR journal_id IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_migration_event_map_operation
    ON migration_event_map (operation_id, disposition);

CREATE TABLE IF NOT EXISTS migration_parity_reports (
    report_id UUID PRIMARY KEY,
    operation_id UUID NOT NULL
        REFERENCES migration_operations (operation_id),
    seq BIGINT NOT NULL,
    state VARCHAR(4) NOT NULL,
    source_high_water BIGINT NOT NULL,
    checks JSONB NOT NULL,
    source_digest TEXT NOT NULL,
    projection_digest TEXT NOT NULL,
    evidence_id UUID,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (operation_id, seq),
    CHECK (state IN ('PASS', 'FAIL'))
);
CREATE INDEX IF NOT EXISTS idx_migration_parity_reports_operation
    ON migration_parity_reports (operation_id, seq DESC);

-- Service-principal commands (the §18.2 replay principal) write receipts
-- and audit rows: 'SERVICE_PRINCIPAL' is 17 chars and the P06 columns were
-- VARCHAR(16). Widening to the catalog's VARCHAR(24) convention is purely
-- additive — no rewrite, no data change, safe to re-run.
ALTER TABLE command_receipts ALTER COLUMN principal_kind TYPE VARCHAR(24);
ALTER TABLE command_audit_events ALTER COLUMN principal_kind TYPE VARCHAR(24);
