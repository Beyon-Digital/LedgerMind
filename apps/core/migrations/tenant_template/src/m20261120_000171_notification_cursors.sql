-- Phase 3h (requirements 8.1 to 8.5): where each person last looked at Needs you.
--
-- One row per membership: `seen_through` is the time of the newest Needs-you
-- item the person had listed when they last opened the notifications control.
-- It is a cursor, not an acknowledgement: nothing here resolves or hides an
-- item (requirement 8.4), and it only ever moves forward and never past the
-- server's own clock (`workflow.inbox.mark_seen` stores
-- `GREATEST(seen_through, LEAST(sent, now()))`). The membership belongs to one
-- entity and one person, so the cursor is per person per workspace.
--
-- Unlike the append-only follow-up tables this row is updated in place, which is
-- what `row_version` counts. Plain DDL: the template applier runs inside an
-- outer transaction.
CREATE TABLE IF NOT EXISTS notification_cursors (
    membership_id UUID        PRIMARY KEY,
    entity_id     UUID        NOT NULL,
    user_id       UUID        NOT NULL,
    seen_through  TIMESTAMPTZ NOT NULL,
    row_version   BIGINT      NOT NULL DEFAULT 1 CHECK (row_version >= 1),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
