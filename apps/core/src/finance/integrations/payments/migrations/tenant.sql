-- Finance OS — K04 provider-payment-connector tenant tables.
--
-- Provider connections (server-owned tenant↔provider mapping), the
-- dispatch lifecycle rows (distinct ACCEPTED → SUBMITTED → SETTLED with
-- FAILED/REFUNDED/CHARGEBACK terminal edges), verified provider events,
-- and staged settlement reports/lines feeding the K01→K03 bank-side
-- pipeline. Idempotent: DO-blocks for enums, IF NOT EXISTS for
-- tables/indexes.

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
    WHERE t.typname = 'psp_connection_mode'
      AND n.nspname = current_schema()
  ) THEN
    CREATE TYPE psp_connection_mode AS ENUM ('SANDBOX', 'LIVE');
  END IF;
END $$;

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
    WHERE t.typname = 'psp_connection_status'
      AND n.nspname = current_schema()
  ) THEN
    CREATE TYPE psp_connection_status AS ENUM ('PENDING_ACTIVATION', 'ACTIVE', 'DISABLED');
  END IF;
END $$;

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
    WHERE t.typname = 'psp_dispatch_state'
      AND n.nspname = current_schema()
  ) THEN
    CREATE TYPE psp_dispatch_state AS ENUM
      ('ACCEPTED', 'SUBMITTED', 'SETTLED', 'FAILED', 'REFUNDED', 'CHARGEBACK');
  END IF;
END $$;

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
    WHERE t.typname = 'psp_dispatch_reconciliation'
      AND n.nspname = current_schema()
  ) THEN
    CREATE TYPE psp_dispatch_reconciliation AS ENUM ('PARKED', 'RECONCILED', 'REDRIVEN');
  END IF;
END $$;

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
    WHERE t.typname = 'psp_event_apply'
      AND n.nspname = current_schema()
  ) THEN
    CREATE TYPE psp_event_apply AS ENUM
      ('APPLIED', 'SUPERSEDED', 'CONFLICT', 'PARKED', 'DUPLICATE');
  END IF;
END $$;

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
    WHERE t.typname = 'psp_settlement_status'
      AND n.nspname = current_schema()
  ) THEN
    CREATE TYPE psp_settlement_status AS ENUM ('STAGED', 'LANDED', 'CONFLICT');
  END IF;
END $$;

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
    WHERE t.typname = 'psp_settlement_line_status'
      AND n.nspname = current_schema()
  ) THEN
    CREATE TYPE psp_settlement_line_status AS ENUM
      ('STAGED', 'LANDED', 'DUPLICATE', 'CONFLICT');
  END IF;
END $$;

-- Server-owned tenant↔provider connection. `webhook_secret` is the
-- sandbox verifier's shared secret — real credentials live outside the
-- row (descriptor-declared credential slots only).
CREATE TABLE IF NOT EXISTS provider_connections (
  connection_id          UUID PRIMARY KEY,
  entity_id              UUID NOT NULL,
  provider               VARCHAR(63) NOT NULL,
  connection_key         VARCHAR(64) NOT NULL,
  connector_impl         VARCHAR(64) NOT NULL,
  mode                   psp_connection_mode NOT NULL,
  status                 psp_connection_status NOT NULL,
  webhook_secret         VARCHAR(255) NOT NULL,
  webhook_verifier       VARCHAR(64) NOT NULL DEFAULT 'sha256-ts-v1',
  replay_window_secs     BIGINT NOT NULL DEFAULT 300,
  bank_account_id        UUID NOT NULL REFERENCES bank_accounts(bank_account_id),
  activated_approval_id  UUID,
  created_command_id     UUID NOT NULL,
  created_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  row_version            BIGINT NOT NULL DEFAULT 0,
  UNIQUE (entity_id, provider, connection_key)
);
CREATE INDEX IF NOT EXISTS provider_connections_entity_idx
  ON provider_connections (entity_id, status);

-- One dispatch per payment intent. `effect_id` links the K04-owned
-- `psp-submit:{intent}` external effect; `provider_idempotency_key` is
-- sent verbatim on every attempt (never regenerated). Frozen material
-- snapshot keeps the settle path honest — a webhook's amount/currency
-- must match these before it moves money.
CREATE TABLE IF NOT EXISTS provider_dispatches (
  dispatch_id              UUID PRIMARY KEY,
  entity_id                UUID NOT NULL,
  connection_id            UUID NOT NULL REFERENCES provider_connections(connection_id),
  intent_id                UUID NOT NULL REFERENCES payment_intents(intent_id),
  effect_id                UUID NOT NULL REFERENCES external_effects(effect_id),
  provider                 VARCHAR(63) NOT NULL,
  provider_idempotency_key VARCHAR(128) NOT NULL,
  provider_ref             VARCHAR(256),
  amount                   NUMERIC(28,4) NOT NULL CHECK (amount > 0),
  currency                 CHAR(3) NOT NULL,
  party_id                 UUID NOT NULL,
  beneficiary_id           UUID NOT NULL,
  beneficiary_revision     BIGINT NOT NULL,
  funding_account_id       UUID NOT NULL,
  book_id                  UUID NOT NULL,
  value_date               DATE NOT NULL,
  targets                  JSONB NOT NULL,
  state                    psp_dispatch_state NOT NULL,
  reconciliation           psp_dispatch_reconciliation,
  payment_id               UUID,
  lease_owner              VARCHAR(128),
  fencing                  BIGINT,
  lease_ms                 BIGINT,
  submission_attempts      BIGINT NOT NULL DEFAULT 0,
  created_command_id       UUID NOT NULL,
  created_at               TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at               TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  row_version              BIGINT NOT NULL DEFAULT 0,
  UNIQUE (entity_id, intent_id),
  UNIQUE (entity_id, connection_id, provider_idempotency_key),
  UNIQUE (effect_id)
);
CREATE INDEX IF NOT EXISTS provider_dispatches_ref_idx
  ON provider_dispatches (entity_id, connection_id, provider_ref);
CREATE INDEX IF NOT EXISTS provider_dispatches_state_idx
  ON provider_dispatches (entity_id, state) WHERE reconciliation IS NOT NULL;

-- Typed transition guard — ACCEPTED → SUBMITTED → SETTLED plus
-- FAILED/REFUNDED/CHARGEBACK terminal edges. Forward skips are allowed
-- (a provider may jump straight to SETTLED); retrograde or contradictory
-- moves are rejected at the DB layer.
CREATE OR REPLACE FUNCTION psp_dispatch_guard() RETURNS trigger AS $$
BEGIN
  IF NEW.state IS DISTINCT FROM OLD.state THEN
    IF NOT (
      (OLD.state = 'ACCEPTED'  AND NEW.state IN ('SUBMITTED','SETTLED','FAILED')) OR
      (OLD.state = 'SUBMITTED' AND NEW.state IN ('SETTLED','FAILED')) OR
      (OLD.state = 'SETTLED'   AND NEW.state IN ('REFUNDED','CHARGEBACK'))
    ) THEN
      RAISE EXCEPTION 'psp.dispatch_bad_edge % -> %', OLD.state, NEW.state
        USING ERRCODE = 'check_violation';
    END IF;
  END IF;
  RETURN NEW;
END $$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS provider_dispatches_guard ON provider_dispatches;
CREATE TRIGGER provider_dispatches_guard
  BEFORE UPDATE ON provider_dispatches
  FOR EACH ROW EXECUTE FUNCTION psp_dispatch_guard();

-- Verified provider events (append-only). Dedupe claim:
-- (entity, connection, provider_event_id). `event_source` marks PROVIDER
-- webhook rows vs OPERATOR attestations — both land here so the audit
-- surface is one place.
CREATE TABLE IF NOT EXISTS provider_events (
  provider_event_row_id  UUID PRIMARY KEY,
  entity_id              UUID NOT NULL,
  connection_id          UUID NOT NULL REFERENCES provider_connections(connection_id),
  dispatch_id            UUID REFERENCES provider_dispatches(dispatch_id),
  provider_event_id      VARCHAR(128) NOT NULL,
  kind                   VARCHAR(16) NOT NULL CHECK (kind IN
    ('ACCEPTED','SUBMITTED','SETTLED','FAILED','REFUNDED','CHARGEBACK')),
  provider_ref           VARCHAR(256),
  amount                 NUMERIC(28,4),
  currency               CHAR(3),
  event_source           VARCHAR(16) NOT NULL CHECK (event_source IN ('PROVIDER','OPERATOR')),
  occurred_at            TIMESTAMPTZ NOT NULL,
  applied                psp_event_apply NOT NULL,
  payment_id             UUID,
  work_item_id           UUID,
  raw                    JSONB NOT NULL,
  received_command_id    UUID NOT NULL,
  received_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  UNIQUE (entity_id, connection_id, provider_event_id)
);
CREATE INDEX IF NOT EXISTS provider_events_dispatch_idx
  ON provider_events (entity_id, dispatch_id);

-- Staged settlement reports — `(entity, connection, provider_report_id)`
-- is the redelivery claim; `content_sha256` distinguishes a re-sent
-- identical report from a mutated one (conflict, never overwrite).
CREATE TABLE IF NOT EXISTS provider_settlement_reports (
  report_row_id          UUID PRIMARY KEY,
  entity_id              UUID NOT NULL,
  connection_id          UUID NOT NULL REFERENCES provider_connections(connection_id),
  provider_report_id     VARCHAR(128) NOT NULL,
  content_sha256         CHAR(64) NOT NULL,
  generated_at           VARCHAR(64) NOT NULL,
  entry_count            INTEGER NOT NULL,
  status                 psp_settlement_status NOT NULL DEFAULT 'STAGED',
  import_id              UUID REFERENCES bank_imports(import_id),
  staged_command_id      UUID NOT NULL,
  landed_command_id      UUID,
  staged_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  landed_at              TIMESTAMPTZ,
  row_version            BIGINT NOT NULL DEFAULT 0,
  UNIQUE (entity_id, connection_id, provider_report_id)
);

-- Normalized settlement lines. Cross-report dedupe:
-- (entity, connection, provider_ref) — a payout redelivered inside a
-- later report dedupes onto the earlier line row; different material
-- under the same ref conflicts via `material_digest`. `staged_row_id` +
-- `bank_line_id` back-link into K01's import pipeline.
CREATE TABLE IF NOT EXISTS provider_settlement_lines (
  line_row_id            UUID PRIMARY KEY,
  entity_id              UUID NOT NULL,
  report_row_id          UUID NOT NULL REFERENCES provider_settlement_reports(report_row_id),
  connection_id          UUID NOT NULL REFERENCES provider_connections(connection_id),
  row_index              BIGINT NOT NULL,
  provider_ref           VARCHAR(128) NOT NULL,
  kind                   VARCHAR(16) NOT NULL CHECK (kind IN
    ('PAYOUT','FEE','CHARGE','REFUND','CHARGEBACK','ADJUSTMENT')),
  direction              VARCHAR(6) NOT NULL CHECK (direction IN ('DEBIT','CREDIT')),
  amount                 NUMERIC(28,4) NOT NULL CHECK (amount > 0),
  currency               CHAR(3) NOT NULL,
  booking_date           DATE NOT NULL,
  value_date             DATE,
  description            VARCHAR(512) NOT NULL DEFAULT '',
  dispatch_id            UUID REFERENCES provider_dispatches(dispatch_id),
  payment_id             UUID,
  material_digest        CHAR(64) NOT NULL,
  staged_row_id          UUID,
  bank_line_id           UUID,
  status                 psp_settlement_line_status NOT NULL DEFAULT 'STAGED',
  created_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  UNIQUE (entity_id, connection_id, provider_ref),
  UNIQUE (report_row_id, row_index)
);
CREATE INDEX IF NOT EXISTS provider_settlement_lines_report_idx
  ON provider_settlement_lines (report_row_id, row_index);
