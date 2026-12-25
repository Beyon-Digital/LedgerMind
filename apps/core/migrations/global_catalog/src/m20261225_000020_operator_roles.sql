-- What each platform operator may do. Existing operators could do everything,
-- so they become owners; so does a row the documented first-owner SQL inserts
-- without naming a role. Additive and re-runnable.
ALTER TABLE global_catalog.platform_admins
    ADD COLUMN IF NOT EXISTS role TEXT NOT NULL DEFAULT 'owner'
        CHECK (role IN ('owner', 'operator', 'support', 'viewer'));
-- When the present role was given (`created_at` stays when the row was made).
ALTER TABLE global_catalog.platform_admins
    ADD COLUMN IF NOT EXISTS granted_at TIMESTAMPTZ;
UPDATE global_catalog.platform_admins SET granted_at = created_at WHERE granted_at IS NULL;
ALTER TABLE global_catalog.platform_admins ALTER COLUMN granted_at SET DEFAULT NOW();
ALTER TABLE global_catalog.platform_admins ALTER COLUMN granted_at SET NOT NULL;
