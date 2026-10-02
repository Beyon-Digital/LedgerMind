-- Finance OS P03 — tenant-local legal entity profile (handoff §5.2).
--
-- Applied inside each tenant schema (search_path-scoped). One singleton row
-- gives the tenant's financial write path its identity context without a
-- catalog read per operation. `primary_book_id` stays unfk'd on purpose:
-- P04 owns the books tables and wires the constraint when they exist.

CREATE TABLE IF NOT EXISTS legal_entity_profile (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    entity_id UUID NOT NULL,
    organization_id UUID NOT NULL,
    display_name VARCHAR(255) NOT NULL,
    legal_details JSONB NOT NULL DEFAULT '{}'::jsonb,
    functional_currency CHAR(3) NOT NULL,
    accounting_timezone VARCHAR(64) NOT NULL,
    country_pack_version VARCHAR(64) NOT NULL DEFAULT 'unassigned',
    profile_version INTEGER NOT NULL DEFAULT 1,
    primary_book_id UUID,
    migration_state VARCHAR(32) NOT NULL DEFAULT 'SEEDED',
    version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
