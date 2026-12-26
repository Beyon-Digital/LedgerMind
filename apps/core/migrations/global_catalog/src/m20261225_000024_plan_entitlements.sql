-- What a plan carries. A flag's value is 'true'; a limit's is a decimal or a
-- whole number as text (`admin::entitlements` holds the list). No prices.
CREATE TABLE IF NOT EXISTS global_catalog.plan_entitlements (
    plan_id UUID NOT NULL REFERENCES global_catalog.plans (id) ON DELETE CASCADE,
    entitlement TEXT NOT NULL CHECK (entitlement ~ '^[a-z0-9_]{1,64}$'),
    value TEXT NOT NULL CHECK (length(value) BETWEEN 1 AND 40),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (plan_id, entitlement)
);
