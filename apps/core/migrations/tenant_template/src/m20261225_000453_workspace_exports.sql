-- Files an owner asked for: the audit log of a period, or the whole workspace.
-- The worker lane `workspace.exports` prepares them one step at a time.
CREATE TABLE IF NOT EXISTS workspace_exports (
    id             UUID PRIMARY KEY,
    kind           VARCHAR(16) NOT NULL CHECK (kind IN ('AUDIT', 'WORKSPACE')),
    from_date      DATE,
    to_date        DATE,
    status         VARCHAR(16) NOT NULL DEFAULT 'QUEUED'
                   CHECK (status IN ('QUEUED', 'RUNNING', 'READY', 'FAILED', 'EXPIRED')),
    -- What the next step makes.
    stage          VARCHAR(16) NOT NULL DEFAULT 'DATA'
                   CHECK (stage IN ('DATA', 'DOCUMENTS', 'MANIFEST', 'DONE')),
    -- The last document already packed.
    after_document UUID,
    document_parts INTEGER NOT NULL DEFAULT 0,
    -- [{name, key, bytes, sha256}], in order.
    files          JSONB NOT NULL DEFAULT '[]'::jsonb,
    -- What the manifest will say: tables, rows, what was left out.
    notes          JSONB NOT NULL DEFAULT '{}'::jsonb,
    failures       INTEGER NOT NULL DEFAULT 0,
    failure        VARCHAR(200),
    lease_token    UUID,
    lease_until    TIMESTAMPTZ,
    requested_by   UUID NOT NULL,
    requested_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    ready_at       TIMESTAMPTZ,
    expires_at     TIMESTAMPTZ,
    CHECK (from_date IS NULL OR to_date IS NULL OR from_date <= to_date)
);
-- One at a time.
CREATE UNIQUE INDEX IF NOT EXISTS workspace_exports_one_open
    ON workspace_exports ((TRUE)) WHERE status IN ('QUEUED', 'RUNNING');
