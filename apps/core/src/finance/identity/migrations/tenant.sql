-- Finance OS P03 — tenant-local legal entity profile extension.
--
-- The canonical `legal_entity_profile` table is owned by tenant migration
-- m20261002_000114 (P04): PK on entity_id, NOT NULL legal_name, FK'd
-- primary_book_id. This fragment only adds the columns P03's provisioning
-- needs that 000114 did not carry. Idempotent — safe to re-apply at the
-- schema-expand step and on tenants provisioned before it was registered.

ALTER TABLE legal_entity_profile
    ADD COLUMN IF NOT EXISTS organization_id UUID,
    ADD COLUMN IF NOT EXISTS legal_details JSONB NOT NULL DEFAULT '{}'::jsonb;
