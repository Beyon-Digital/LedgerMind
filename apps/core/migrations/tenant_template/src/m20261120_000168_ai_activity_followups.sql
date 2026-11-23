-- Phase 3d (requirements 1.3 and 1.7): what a person did about an AI write
-- that executed on its own.
--
-- `ai_activity_followups` is append-only. A row says one person looked at a
-- policy-executed AI write (`REVIEWED`, "Looks right") or undid it (`UNDONE`).
-- The primary key makes each of the two follow-ups happen at most once per
-- approval whoever clicks and whichever idempotency key they send, so "once"
-- is a property of the stored rows and not of a key a client chooses. An
-- UNDONE row is never trusted on its own: the item reads as undone only when
-- the record itself is compensated (a reversing journal, a discarded draft, a
-- resolved dispute), and the row only ever names the compensating command.
--
-- The existing `workflow_append_only()` trigger function (workflow tables
-- migration) refuses UPDATE and DELETE. Plain DDL: the template applier runs
-- inside an outer transaction.
CREATE TABLE IF NOT EXISTS ai_activity_followups (
    approval_id         UUID        NOT NULL REFERENCES approvals (approval_id),
    kind                VARCHAR(16) NOT NULL CHECK (kind IN ('REVIEWED', 'UNDONE')),
    entity_id           UUID        NOT NULL,
    actor_membership_id UUID        NOT NULL,
    actor_user_id       UUID        NOT NULL,
    command_id          UUID,
    recorded_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (approval_id, kind)
);

DROP TRIGGER IF EXISTS ai_activity_followups_append_only ON ai_activity_followups;
CREATE TRIGGER ai_activity_followups_append_only
    BEFORE UPDATE OR DELETE ON ai_activity_followups
    FOR EACH ROW EXECUTE FUNCTION workflow_append_only();

-- The Done for you read and the activity log both list the governed AI writes
-- of one entity, newest first; nothing else is in this index.
CREATE INDEX IF NOT EXISTS approvals_ai_idx
    ON approvals (entity_id, created_at DESC)
    WHERE proposal_ref LIKE 'copilot:%';
