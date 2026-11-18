-- Platform administrator allowlist (global catalog).
--
-- The auth service does not gate app-defined scopes per user, so a verified
-- `platform:admin` scope alone is not proof of operator status. The admin API
-- additionally requires an ACTIVE row here for the token subject: a row with
-- revoked_at IS NULL. Manage rows with SQL; see docs/admin/api-contract.md.
--
-- Re-runnable (IF NOT EXISTS); creates a new table only.
CREATE TABLE IF NOT EXISTS global_catalog.platform_admins (
    user_id UUID PRIMARY KEY,
    granted_by TEXT NOT NULL CHECK (btrim(granted_by) <> ''),
    note TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_at TIMESTAMPTZ
);
