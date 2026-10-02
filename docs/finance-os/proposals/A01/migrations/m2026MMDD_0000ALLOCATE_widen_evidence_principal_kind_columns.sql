-- A01 — widen evidence principal-kind columns to VARCHAR(24).
--
-- `Principal::kind_str()` yields 'USER' or 'SERVICE_PRINCIPAL' (17 chars).
-- The P09 evidence DDL declared the `*_by_kind` columns VARCHAR(16), so any
-- service-principal-authored evidence insert overflows:
--   error returned from database: value too long for type character varying(16)
-- A01 is the first lane that records evidence as a service principal — the
-- copilot's bound-approval request (request_approval writes the APPROVAL
-- evidence object via objects::record -> created_by_kind) and every scoped
-- memory note (agent.memory.record -> objects::record) hit this.
-- The canonical tenant template already widened command_receipts and
-- command_audit_events for the §18.2 replay principal; this is the evidence
-- side of the same contract.
--
-- Widening VARCHAR is metadata-only: no table rewrite, no data change.
-- Re-running ALTER COLUMN TYPE to the same width is a no-op, so the
-- statements are safe under the transactional tenant migration applier
-- (§18.3) and under module-ddl fixture re-application.

ALTER TABLE evidence_objects ALTER COLUMN created_by_kind TYPE VARCHAR(24);
ALTER TABLE evidence_versions ALTER COLUMN created_by_kind TYPE VARCHAR(24);
ALTER TABLE evidence_links ALTER COLUMN asserted_by_kind TYPE VARCHAR(24);
ALTER TABLE evidence_links ALTER COLUMN verified_by_kind TYPE VARCHAR(24);
ALTER TABLE extraction_runs ALTER COLUMN reviewed_by_kind TYPE VARCHAR(24);
ALTER TABLE extraction_runs ALTER COLUMN created_by_kind TYPE VARCHAR(24);
