-- Workflow kernel (P10) tenant DDL — policy sets + rules + recorded
-- decisions, shared approvals + steps, work items, action previews.
-- Idempotent: enum guards swallow duplicate_object, tables/indexes use
-- IF NOT EXISTS, trigger functions use CREATE OR REPLACE.

-- ---------------------------------------------------------------------------
-- Enum types
-- ---------------------------------------------------------------------------

DO $$ BEGIN
  CREATE TYPE policy_effect AS ENUM ('ALLOW','DENY','REQUIRE_APPROVAL');
EXCEPTION WHEN duplicate_object THEN NULL; END $$;

DO $$ BEGIN
  CREATE TYPE policy_set_status AS ENUM ('DRAFT','ACTIVE','RETIRED');
EXCEPTION WHEN duplicate_object THEN NULL; END $$;

DO $$ BEGIN
  CREATE TYPE approval_state AS ENUM ('REQUESTED','APPROVED','REJECTED','EXPIRED','REVOKED');
EXCEPTION WHEN duplicate_object THEN NULL; END $$;

DO $$ BEGIN
  CREATE TYPE approval_step_decision AS ENUM ('APPROVE','REJECT');
EXCEPTION WHEN duplicate_object THEN NULL; END $$;

DO $$ BEGIN
  CREATE TYPE work_item_status AS ENUM
    ('OPEN','IN_PROGRESS','BLOCKED','SNOOZED','RESOLVED','DISMISSED','SUPERSEDED');
EXCEPTION WHEN duplicate_object THEN NULL; END $$;

DO $$ BEGIN
  CREATE TYPE action_preview_status AS ENUM ('VALID','EXECUTED','STALE','EXPIRED');
EXCEPTION WHEN duplicate_object THEN NULL; END $$;

-- ---------------------------------------------------------------------------
-- policy_sets — one revision is one immutable rule-set identity; at most
-- one ACTIVE revision per (entity, name).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS policy_sets (
  policy_set_id  uuid PRIMARY KEY,
  entity_id      uuid NOT NULL,
  name           varchar(128) NOT NULL,
  revision       integer NOT NULL,
  status         policy_set_status NOT NULL DEFAULT 'DRAFT',
  description    varchar(512),
  default_effect policy_effect NOT NULL DEFAULT 'DENY',
  rules_digest   char(64) NOT NULL,
  created_by     jsonb NOT NULL,
  created_at     timestamptz NOT NULL DEFAULT now(),
  row_version    bigint NOT NULL DEFAULT 1,
  UNIQUE (entity_id, name, revision)
);

CREATE UNIQUE INDEX IF NOT EXISTS policy_sets_one_active
  ON policy_sets (entity_id, name) WHERE status = 'ACTIVE';

-- policy_rules — allowlisted declarative conditions; append-only.
CREATE TABLE IF NOT EXISTS policy_rules (
  rule_id       uuid PRIMARY KEY,
  policy_set_id uuid NOT NULL REFERENCES policy_sets (policy_set_id),
  ordinal       integer NOT NULL,
  effect        policy_effect NOT NULL,
  rule_key      varchar(64) NOT NULL,
  name          varchar(128) NOT NULL,
  condition     jsonb NOT NULL,
  approval_spec jsonb,
  created_at    timestamptz NOT NULL DEFAULT now(),
  UNIQUE (policy_set_id, rule_key),
  UNIQUE (policy_set_id, ordinal)
);

-- policy_decisions — the recorded, explainable evaluation ledger.
-- decision_id is deterministic over the canonical evaluation input.
CREATE TABLE IF NOT EXISTS policy_decisions (
  decision_id           uuid PRIMARY KEY,
  entity_id             uuid NOT NULL,
  book_id               uuid,
  policy_set_id         uuid,
  policy_revision       varchar(128),
  principal             jsonb NOT NULL,
  membership_id         uuid,
  authorization_version integer NOT NULL,
  scopes                jsonb NOT NULL,
  capabilities          jsonb NOT NULL,
  command_type          varchar(128) NOT NULL,
  contract_version      integer NOT NULL,
  target                jsonb,
  payload_digest        char(64) NOT NULL,
  channel               varchar(24),
  input_hash            char(64) NOT NULL,
  input_facts           jsonb NOT NULL,
  outcome               policy_effect NOT NULL,
  matched_rules         jsonb NOT NULL,
  explanation           jsonb NOT NULL,
  command_id            uuid,
  created_at            timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS policy_decisions_entity_idx
  ON policy_decisions (entity_id, created_at DESC);

-- ---------------------------------------------------------------------------
-- approvals — the shared bound authority CommandEnvelope.approval_id
-- points at. Binding columns are frozen at request; lifecycle moves are
-- enumerated and trigger-enforced.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS approvals (
  approval_id             uuid PRIMARY KEY,
  entity_id               uuid NOT NULL,
  book_id                 uuid,
  request_nonce           bigint NOT NULL DEFAULT 1,
  operation               varchar(128) NOT NULL,
  contract_version        integer NOT NULL,
  bound_digest            char(64) NOT NULL,
  source_kind             varchar(64),
  source_id               varchar(128),
  source_version          bigint,
  amount                  numeric(28,4),
  currency                varchar(3),
  beneficiary_id          uuid,
  beneficiary_revision    bigint,
  policy_versions         jsonb NOT NULL DEFAULT '{}'::jsonb,
  approver_spec           jsonb NOT NULL,
  expires_at              timestamptz NOT NULL,
  impact_preview          jsonb NOT NULL DEFAULT '{}'::jsonb,
  requester               jsonb NOT NULL,
  requester_membership_id uuid,
  requester_auth_version  integer,
  request_channel         varchar(24),
  proposal_ref            varchar(128),
  state                   approval_state NOT NULL DEFAULT 'REQUESTED',
  decided_at              timestamptz,
  decision_reason         text,
  consumed_command_id     uuid,
  work_item_id            uuid,
  evidence_id             uuid,
  created_at              timestamptz NOT NULL DEFAULT now(),
  updated_at              timestamptz NOT NULL DEFAULT now(),
  row_version             bigint NOT NULL DEFAULT 1,
  UNIQUE (entity_id, operation, bound_digest, request_nonce)
);

CREATE INDEX IF NOT EXISTS approvals_entity_state_idx
  ON approvals (entity_id, state, created_at DESC);
CREATE INDEX IF NOT EXISTS approvals_source_idx
  ON approvals (entity_id, source_kind, source_id) WHERE source_kind IS NOT NULL;

-- approval_steps — append-only decisions; UNIQUE(approval, actor) means a
-- user cannot decide the same approval twice.
CREATE TABLE IF NOT EXISTS approval_steps (
  step_id                uuid PRIMARY KEY,
  approval_id            uuid NOT NULL REFERENCES approvals (approval_id),
  seq                    integer NOT NULL,
  actor                  jsonb NOT NULL,
  actor_membership_id    uuid NOT NULL,
  authorization_version  integer NOT NULL,
  decision               approval_step_decision NOT NULL,
  reason                 text,
  decided_at             timestamptz NOT NULL DEFAULT now(),
  UNIQUE (approval_id, actor_membership_id),
  UNIQUE (approval_id, seq)
);

-- ---------------------------------------------------------------------------
-- work_items — durable attention rows. Single-owner claim via the P08
-- lease triple; dedupe is unique per (entity, dedupe_key).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS work_items (
  work_item_id           uuid PRIMARY KEY,
  entity_id              uuid NOT NULL,
  book_id                uuid,
  item_type              varchar(64) NOT NULL,
  source_kind            varchar(64),
  source_id              varchar(128),
  source_version         bigint,
  title_key              varchar(128) NOT NULL,
  safe_parameters        jsonb NOT NULL DEFAULT '{}'::jsonb,
  reason_code            varchar(64),
  priority               integer NOT NULL DEFAULT 50,
  due_at                 timestamptz,
  queue                  varchar(64) NOT NULL DEFAULT 'default',
  status                 work_item_status NOT NULL DEFAULT 'OPEN',
  available_actions      jsonb NOT NULL DEFAULT '[]'::jsonb,
  blocked_reasons        jsonb NOT NULL DEFAULT '[]'::jsonb,
  evidence_refs          jsonb NOT NULL DEFAULT '[]'::jsonb,
  required               boolean NOT NULL DEFAULT false,
  dedupe_key             varchar(255) NOT NULL,
  claimed_by             jsonb,
  lease_owner            varchar(128),
  lease_expiry           timestamptz,
  fencing                bigint NOT NULL DEFAULT 0,
  snoozed_until          timestamptz,
  resolved_by            varchar(128),
  resolved_at            timestamptz,
  resolution             text,
  resolution_command_id  uuid,
  created_at             timestamptz NOT NULL DEFAULT now(),
  updated_at             timestamptz NOT NULL DEFAULT now(),
  row_version            bigint NOT NULL DEFAULT 1,
  UNIQUE (entity_id, dedupe_key)
);

CREATE INDEX IF NOT EXISTS work_items_queue_idx
  ON work_items (entity_id, queue, status, priority DESC, due_at ASC NULLS LAST);
CREATE INDEX IF NOT EXISTS work_items_source_idx
  ON work_items (source_kind, source_id) WHERE source_kind IS NOT NULL;
CREATE INDEX IF NOT EXISTS work_items_lease_idx
  ON work_items (status, lease_expiry) WHERE status = 'IN_PROGRESS';

-- ---------------------------------------------------------------------------
-- action_previews — the materialized plan a command would execute.
-- Binding columns are frozen at create; VALID → EXECUTED/STALE/EXPIRED.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS action_previews (
  preview_id           uuid PRIMARY KEY,
  entity_id            uuid NOT NULL,
  book_id              uuid,
  attempt_no           integer NOT NULL DEFAULT 1,
  principal            jsonb NOT NULL,
  principal_id         uuid NOT NULL,
  membership_id        uuid NOT NULL,
  authorization_version integer NOT NULL,
  command_type         varchar(128) NOT NULL,
  contract_version     integer NOT NULL,
  bound_digest         char(64) NOT NULL,
  target               jsonb,
  policy_set_id        uuid,
  policy_revision      varchar(128),
  policy_decision_id   uuid,
  policy_outcome       policy_effect,
  plan                 jsonb NOT NULL,
  intended_effects     jsonb NOT NULL DEFAULT '[]'::jsonb,
  evidence_refs        jsonb NOT NULL DEFAULT '[]'::jsonb,
  status               action_preview_status NOT NULL DEFAULT 'VALID',
  expires_at           timestamptz NOT NULL,
  executed_command_id  uuid,
  staleness_reason     varchar(64),
  evidence_id          uuid,
  created_at           timestamptz NOT NULL DEFAULT now(),
  updated_at           timestamptz NOT NULL DEFAULT now(),
  row_version          bigint NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS action_previews_dedupe_idx
  ON action_previews (entity_id, membership_id, command_type, bound_digest,
                      authorization_version, attempt_no);
CREATE INDEX IF NOT EXISTS action_previews_entity_idx
  ON action_previews (entity_id, status, created_at DESC);

-- ---------------------------------------------------------------------------
-- Triggers — append-only ledgers, frozen binding columns, legal
-- transitions, and row_version enforcement.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION workflow_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END $$;

DROP TRIGGER IF EXISTS policy_rules_append_only ON policy_rules;
CREATE TRIGGER policy_rules_append_only
  BEFORE UPDATE OR DELETE ON policy_rules
  FOR EACH ROW EXECUTE FUNCTION workflow_append_only();

DROP TRIGGER IF EXISTS policy_decisions_append_only ON policy_decisions;
CREATE TRIGGER policy_decisions_append_only
  BEFORE UPDATE OR DELETE ON policy_decisions
  FOR EACH ROW EXECUTE FUNCTION workflow_append_only();

DROP TRIGGER IF EXISTS approval_steps_append_only ON approval_steps;
CREATE TRIGGER approval_steps_append_only
  BEFORE UPDATE OR DELETE ON approval_steps
  FOR EACH ROW EXECUTE FUNCTION workflow_append_only();

-- policy_sets: immutable identity/content columns; status transitions
-- DRAFT→{ACTIVE,RETIRED}, ACTIVE→RETIRED.
CREATE OR REPLACE FUNCTION workflow_policy_set_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.policy_set_id IS DISTINCT FROM OLD.policy_set_id
     OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
     OR NEW.name IS DISTINCT FROM OLD.name
     OR NEW.revision IS DISTINCT FROM OLD.revision
     OR NEW.rules_digest IS DISTINCT FROM OLD.rules_digest
     OR NEW.created_by IS DISTINCT FROM OLD.created_by THEN
    RAISE EXCEPTION 'frozen_column_violation:policy_sets';
  END IF;
  IF NOT (OLD.status = 'DRAFT' AND NEW.status IN ('DRAFT','ACTIVE','RETIRED')
      OR OLD.status = 'ACTIVE' AND NEW.status IN ('ACTIVE','RETIRED')
      OR OLD.status = 'RETIRED' AND NEW.status = 'RETIRED') THEN
    RAISE EXCEPTION 'illegal_transition:policy_sets:%:%', OLD.status, NEW.status;
  END IF;
  IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
    RAISE EXCEPTION 'row_version_violation:policy_sets';
  END IF;
  RETURN NEW;
END $$;

DROP TRIGGER IF EXISTS policy_sets_guard ON policy_sets;
CREATE TRIGGER policy_sets_guard
  BEFORE UPDATE ON policy_sets
  FOR EACH ROW EXECUTE FUNCTION workflow_policy_set_guard();

-- approvals: frozen binding columns; REQUESTED → APPROVED/REJECTED/EXPIRED/
-- REVOKED; APPROVED → EXPIRED/REVOKED (consumed is a column, not a state).
CREATE OR REPLACE FUNCTION workflow_approval_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.approval_id IS DISTINCT FROM OLD.approval_id
     OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
     OR NEW.book_id IS DISTINCT FROM OLD.book_id
     OR NEW.request_nonce IS DISTINCT FROM OLD.request_nonce
     OR NEW.operation IS DISTINCT FROM OLD.operation
     OR NEW.contract_version IS DISTINCT FROM OLD.contract_version
     OR NEW.bound_digest IS DISTINCT FROM OLD.bound_digest
     OR NEW.source_kind IS DISTINCT FROM OLD.source_kind
     OR NEW.source_id IS DISTINCT FROM OLD.source_id
     OR NEW.source_version IS DISTINCT FROM OLD.source_version
     OR NEW.amount IS DISTINCT FROM OLD.amount
     OR NEW.currency IS DISTINCT FROM OLD.currency
     OR NEW.beneficiary_id IS DISTINCT FROM OLD.beneficiary_id
     OR NEW.beneficiary_revision IS DISTINCT FROM OLD.beneficiary_revision
     OR NEW.policy_versions IS DISTINCT FROM OLD.policy_versions
     OR NEW.approver_spec IS DISTINCT FROM OLD.approver_spec
     OR NEW.expires_at IS DISTINCT FROM OLD.expires_at
     OR NEW.impact_preview IS DISTINCT FROM OLD.impact_preview
     OR NEW.requester IS DISTINCT FROM OLD.requester
     OR NEW.requester_membership_id IS DISTINCT FROM OLD.requester_membership_id
     OR NEW.requester_auth_version IS DISTINCT FROM OLD.requester_auth_version
     OR NEW.request_channel IS DISTINCT FROM OLD.request_channel
     OR NEW.proposal_ref IS DISTINCT FROM OLD.proposal_ref
     OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
    RAISE EXCEPTION 'frozen_column_violation:approvals';
  END IF;
  IF NOT (OLD.state = 'REQUESTED'
            AND NEW.state IN ('REQUESTED','APPROVED','REJECTED','EXPIRED','REVOKED')
      OR OLD.state = 'APPROVED' AND NEW.state IN ('APPROVED','EXPIRED','REVOKED')
      OR OLD.state = 'REJECTED' AND NEW.state = 'REJECTED'
      OR OLD.state = 'EXPIRED' AND NEW.state = 'EXPIRED'
      OR OLD.state = 'REVOKED' AND NEW.state = 'REVOKED') THEN
    RAISE EXCEPTION 'illegal_transition:approvals:%:%', OLD.state, NEW.state;
  END IF;
  IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
    RAISE EXCEPTION 'row_version_violation:approvals';
  END IF;
  RETURN NEW;
END $$;

DROP TRIGGER IF EXISTS approvals_guard ON approvals;
CREATE TRIGGER approvals_guard
  BEFORE UPDATE ON approvals
  FOR EACH ROW EXECUTE FUNCTION workflow_approval_guard();

-- work_items: frozen identity/source columns; the §8.3 lifecycle map.
CREATE OR REPLACE FUNCTION workflow_work_item_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.work_item_id IS DISTINCT FROM OLD.work_item_id
     OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
     OR NEW.dedupe_key IS DISTINCT FROM OLD.dedupe_key THEN
    RAISE EXCEPTION 'frozen_column_violation:work_items';
  END IF;
  IF NOT (OLD.status = 'OPEN'
            AND NEW.status IN ('OPEN','IN_PROGRESS','BLOCKED','SNOOZED',
                               'RESOLVED','DISMISSED','SUPERSEDED')
      OR OLD.status = 'IN_PROGRESS'
            AND NEW.status IN ('IN_PROGRESS','OPEN','BLOCKED','SNOOZED',
                               'RESOLVED','DISMISSED','SUPERSEDED')
      OR OLD.status = 'BLOCKED'
            AND NEW.status IN ('BLOCKED','OPEN','DISMISSED','SUPERSEDED')
      OR OLD.status = 'SNOOZED'
            AND NEW.status IN ('SNOOZED','OPEN','IN_PROGRESS','DISMISSED','SUPERSEDED')
      OR OLD.status IN ('RESOLVED','DISMISSED','SUPERSEDED')
            AND NEW.status = OLD.status) THEN
    RAISE EXCEPTION 'illegal_transition:work_items:%:%', OLD.status, NEW.status;
  END IF;
  IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
    RAISE EXCEPTION 'row_version_violation:work_items';
  END IF;
  RETURN NEW;
END $$;

DROP TRIGGER IF EXISTS work_items_guard ON work_items;
CREATE TRIGGER work_items_guard
  BEFORE UPDATE ON work_items
  FOR EACH ROW EXECUTE FUNCTION workflow_work_item_guard();

-- action_previews: frozen binding/plan columns; VALID → EXECUTED/STALE/
-- EXPIRED only.
CREATE OR REPLACE FUNCTION workflow_preview_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.preview_id IS DISTINCT FROM OLD.preview_id
     OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
     OR NEW.principal_id IS DISTINCT FROM OLD.principal_id
     OR NEW.membership_id IS DISTINCT FROM OLD.membership_id
     OR NEW.command_type IS DISTINCT FROM OLD.command_type
     OR NEW.bound_digest IS DISTINCT FROM OLD.bound_digest
     OR NEW.plan IS DISTINCT FROM OLD.plan
     OR NEW.intended_effects IS DISTINCT FROM OLD.intended_effects
     OR NEW.target IS DISTINCT FROM OLD.target THEN
    RAISE EXCEPTION 'frozen_column_violation:action_previews';
  END IF;
  IF NOT (OLD.status = 'VALID' AND NEW.status IN ('VALID','EXECUTED','STALE','EXPIRED')
      OR OLD.status = 'EXECUTED' AND NEW.status = 'EXECUTED'
      OR OLD.status = 'STALE' AND NEW.status = 'STALE'
      OR OLD.status = 'EXPIRED' AND NEW.status = 'EXPIRED') THEN
    RAISE EXCEPTION 'illegal_transition:action_previews:%:%', OLD.status, NEW.status;
  END IF;
  IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
    RAISE EXCEPTION 'row_version_violation:action_previews';
  END IF;
  RETURN NEW;
END $$;

DROP TRIGGER IF EXISTS action_previews_guard ON action_previews;
CREATE TRIGGER action_previews_guard
  BEFORE UPDATE ON action_previews
  FOR EACH ROW EXECUTE FUNCTION workflow_preview_guard();
