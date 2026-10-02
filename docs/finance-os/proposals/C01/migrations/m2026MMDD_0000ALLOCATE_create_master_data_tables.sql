-- Finance OS commercial master data — per-tenant (handoff §10.1, §25 C01).
-- Applied with SET LOCAL search_path to the tenant schema; all names
-- intentionally unqualified and every statement idempotent.
--
-- Design contract:
--  * parties is the single counterpart anchor — one row per real
--    counterparty, never forced into exactly one role. party_roles is the
--    many-role table (CUSTOMER/VENDOR/PAYEE); a closed role is history, a
--    reopened role is a NEW row (the partial unique index counts live
--    membership only).
--  * beneficiary_details stores ONLY masked display + an opaque secret
--    reference — raw bank details never land in this schema (§19.2).
--    Every change appends beneficiary_revisions and bumps
--    current_revision exactly once; approvals bind that revision and
--    `verify_binding` fail-closes with APPROVAL_STALE beneficiary_moved.
--  * legacy_contact_map is the deterministic claim making every legacy
--    contacts.id resolvable forever — P11's migration_event_map pattern.
--    Rows are append-only: the binding never changes once claimed.
--  * account_role_mappings names AR/AP/other semantic accounts
--    explicitly; nothing derives semantics from account names.
--  * No destructive contraction: no DROP of populated tables, no deletes
--    of recorded rows.

-- ---------------------------------------------------------------------------
-- Guards (CREATE OR REPLACE + DROP TRIGGER IF EXISTS — re-appliable).
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION commercial_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END
$$ LANGUAGE plpgsql;

-- Shared row_version + frozen-identity guard for mutable master rows.
CREATE OR REPLACE FUNCTION commercial_row_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:%', TG_TABLE_NAME;
    END IF;
    IF NEW.entity_id IS DISTINCT FROM OLD.entity_id THEN
        RAISE EXCEPTION 'frozen_column_violation:entity_id:%', TG_TABLE_NAME;
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- Beneficiary current: revision steps are strictly +1 under the row lock.
CREATE OR REPLACE FUNCTION commercial_beneficiary_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:beneficiary_details';
    END IF;
    IF NEW.beneficiary_id IS DISTINCT FROM OLD.beneficiary_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.party_id IS DISTINCT FROM OLD.party_id THEN
        RAISE EXCEPTION 'frozen_column_violation:beneficiary_details';
    END IF;
    IF NEW.current_revision <> OLD.current_revision + 1 THEN
        RAISE EXCEPTION 'revision_skip_violation:beneficiary_details';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:beneficiary_details';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- Party roles: identity frozen; a live row may only transition to closed.
CREATE OR REPLACE FUNCTION commercial_role_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:party_roles';
    END IF;
    IF NEW.party_role_id IS DISTINCT FROM OLD.party_role_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.party_id IS DISTINCT FROM OLD.party_id
       OR NEW.role IS DISTINCT FROM OLD.role
       OR NEW.opened_command_id IS DISTINCT FROM OLD.opened_command_id
       OR NEW.opened_at IS DISTINCT FROM OLD.opened_at THEN
        RAISE EXCEPTION 'frozen_column_violation:party_roles';
    END IF;
    IF OLD.closed_at IS NOT NULL OR NEW.closed_at IS NULL THEN
        RAISE EXCEPTION 'role_reopen_violation:party_roles';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- ---------------------------------------------------------------------------
-- Parties + roles (§10.1: one party, one-or-more roles)
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS parties (
    party_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    display_name VARCHAR(255) NOT NULL,
    party_kind VARCHAR(15) NOT NULL,
    external_ref VARCHAR(63),
    status VARCHAR(15) NOT NULL DEFAULT 'ACTIVE',
    notes TEXT NOT NULL DEFAULT '',
    created_command_id UUID NOT NULL,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, external_ref),
    CHECK (party_kind IN ('ORGANIZATION', 'PERSON')),
    CHECK (status IN ('ACTIVE', 'INACTIVE')),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_parties_name
    ON parties (entity_id, display_name, party_id);

DROP TRIGGER IF EXISTS parties_guard ON parties;
CREATE TRIGGER parties_guard BEFORE UPDATE ON parties
    FOR EACH ROW EXECUTE FUNCTION commercial_row_guard();

CREATE TABLE IF NOT EXISTS party_roles (
    party_role_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    role VARCHAR(15) NOT NULL,
    opened_command_id UUID NOT NULL,
    closed_command_id UUID,
    opened_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    closed_at TIMESTAMPTZ,
    CHECK (role IN ('CUSTOMER', 'VENDOR', 'PAYEE')),
    CHECK (closed_at IS NULL OR closed_at >= opened_at)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_party_roles_live
    ON party_roles (party_id, role) WHERE closed_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_party_roles_entity
    ON party_roles (entity_id, role, party_id);

DROP TRIGGER IF EXISTS party_roles_guard ON party_roles;
CREATE TRIGGER party_roles_guard BEFORE UPDATE OR DELETE ON party_roles
    FOR EACH ROW EXECUTE FUNCTION commercial_role_guard();

-- ---------------------------------------------------------------------------
-- Party attributes (addresses / tax identities / contact channels)
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS party_addresses (
    address_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    address_kind VARCHAR(15) NOT NULL,
    line1 VARCHAR(255) NOT NULL,
    line2 VARCHAR(255),
    city VARCHAR(127),
    region VARCHAR(127),
    postal_code VARCHAR(31),
    country_code VARCHAR(2) NOT NULL,
    is_primary BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    CHECK (address_kind IN
        ('REGISTERED', 'BILLING', 'SHIPPING', 'REMIT_TO', 'OTHER')),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_party_addresses_party
    ON party_addresses (party_id);

CREATE TABLE IF NOT EXISTS party_tax_identities (
    tax_identity_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    jurisdiction VARCHAR(2) NOT NULL,
    identity_type VARCHAR(31) NOT NULL,
    identity_value VARCHAR(63) NOT NULL,
    valid_from DATE,
    valid_to DATE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (party_id, jurisdiction, identity_type),
    CHECK (valid_to IS NULL OR valid_from IS NULL OR valid_to >= valid_from),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_party_tax_identities_party
    ON party_tax_identities (party_id);

CREATE TABLE IF NOT EXISTS party_contact_channels (
    contact_channel_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    channel VARCHAR(15) NOT NULL,
    channel_value VARCHAR(255) NOT NULL,
    is_primary BOOLEAN NOT NULL DEFAULT FALSE,
    verified BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    CHECK (channel IN ('EMAIL', 'PHONE', 'OTHER')),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_party_contact_channels_party
    ON party_contact_channels (party_id);

-- ---------------------------------------------------------------------------
-- Payment terms + beneficiary lifecycle
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS payment_terms (
    payment_terms_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    code VARCHAR(31) NOT NULL,
    label VARCHAR(127) NOT NULL,
    due_days INTEGER NOT NULL DEFAULT 0,
    discount_percent NUMERIC(9,6),
    discount_days INTEGER,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code),
    CHECK (due_days >= 0),
    CHECK (discount_days IS NULL OR discount_days >= 0),
    CHECK (discount_days IS NULL OR discount_percent IS NOT NULL),
    CHECK (row_version > 0)
);

CREATE TABLE IF NOT EXISTS beneficiary_details (
    beneficiary_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    label VARCHAR(127) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    -- Masked display only (e.g. '****3000') — never the full number.
    account_display VARCHAR(63) NOT NULL,
    -- Opaque vault / payment-token reference — raw bank detail never lands
    -- in this schema; rotations swap the reference, the bytes stay outside.
    secret_ref VARCHAR(255) NOT NULL,
    -- SHA-256 binding of the current revision's stored detail set.
    detail_hash TEXT NOT NULL,
    status VARCHAR(15) NOT NULL DEFAULT 'ACTIVE',
    current_revision BIGINT NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (party_id, label),
    CHECK (status IN ('ACTIVE', 'RETIRED')),
    CHECK (current_revision > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_beneficiary_details_party
    ON beneficiary_details (party_id);

DROP TRIGGER IF EXISTS beneficiary_details_guard ON beneficiary_details;
CREATE TRIGGER beneficiary_details_guard BEFORE UPDATE OR DELETE
    ON beneficiary_details
    FOR EACH ROW EXECUTE FUNCTION commercial_beneficiary_guard();

CREATE TABLE IF NOT EXISTS beneficiary_revisions (
    beneficiary_revision_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    beneficiary_id UUID NOT NULL REFERENCES beneficiary_details (beneficiary_id),
    revision BIGINT NOT NULL,
    changed_fields TEXT[] NOT NULL,
    previous_detail_hash TEXT,
    detail_hash TEXT NOT NULL,
    reason VARCHAR(255),
    evidence_id UUID,
    approvals_invalidated INTEGER NOT NULL DEFAULT 0,
    command_id UUID NOT NULL,
    actor_kind VARCHAR(24) NOT NULL,
    actor_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (beneficiary_id, revision),
    CHECK (revision > 0),
    CHECK (approvals_invalidated >= 0)
);
CREATE INDEX IF NOT EXISTS idx_beneficiary_revisions_beneficiary
    ON beneficiary_revisions (beneficiary_id, revision DESC);

DROP TRIGGER IF EXISTS beneficiary_revisions_append_only ON beneficiary_revisions;
CREATE TRIGGER beneficiary_revisions_append_only BEFORE UPDATE OR DELETE
    ON beneficiary_revisions
    FOR EACH ROW EXECUTE FUNCTION commercial_append_only();

-- ---------------------------------------------------------------------------
-- Catalog (units / items / prices) — quantities are NUMERIC(28,8)
-- (contract precision-and-rounding), unit prices s8, discounts s6.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS units_of_measure (
    entity_id UUID NOT NULL,
    uom_code VARCHAR(31) NOT NULL,
    label VARCHAR(127) NOT NULL,
    dimension VARCHAR(31) NOT NULL,
    base_ratio NUMERIC(28,8) NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    PRIMARY KEY (entity_id, uom_code),
    CHECK (dimension IN ('COUNT', 'MASS', 'TIME', 'VOLUME', 'LENGTH', 'OTHER')),
    CHECK (base_ratio > 0),
    CHECK (row_version > 0)
);

CREATE TABLE IF NOT EXISTS catalog_items (
    catalog_item_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    sku VARCHAR(63) NOT NULL,
    label VARCHAR(255) NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    item_kind VARCHAR(15) NOT NULL DEFAULT 'GOOD',
    uom_code VARCHAR(31),
    status VARCHAR(15) NOT NULL DEFAULT 'ACTIVE',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, sku),
    CHECK (item_kind IN ('GOOD', 'SERVICE')),
    CHECK (status IN ('ACTIVE', 'INACTIVE')),
    CHECK (row_version > 0),
    FOREIGN KEY (entity_id, uom_code)
        REFERENCES units_of_measure (entity_id, uom_code)
);

CREATE TABLE IF NOT EXISTS prices (
    price_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    catalog_item_id UUID NOT NULL REFERENCES catalog_items (catalog_item_id),
    price_list VARCHAR(31) NOT NULL DEFAULT 'BASE',
    currency VARCHAR(3) NOT NULL,
    unit_price NUMERIC(28,8) NOT NULL,
    valid_from DATE NOT NULL,
    valid_to DATE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (catalog_item_id, price_list, currency, valid_from),
    CHECK (unit_price >= 0),
    CHECK (valid_to IS NULL OR valid_to >= valid_from),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_prices_item
    ON prices (catalog_item_id, currency, valid_from);

-- ---------------------------------------------------------------------------
-- Explicit financial semantics — never inferred from account names.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS account_role_mappings (
    account_role_mapping_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID NOT NULL REFERENCES books (id),
    account_role VARCHAR(31) NOT NULL,
    account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    currency VARCHAR(3),
    priority INTEGER NOT NULL DEFAULT 100,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (book_id, account_role, currency),
    CHECK (account_role IN (
        'AR_CONTROL', 'AP_CONTROL', 'CUSTOMER_ADVANCE', 'VENDOR_ADVANCE',
        'REVENUE_DEFAULT', 'EXPENSE_DEFAULT', 'TAX_PAYABLE',
        'TAX_RECEIVABLE', 'BANK_FEES', 'SUSPENSE')),
    CHECK (row_version > 0)
);
-- A NULL currency is the all-currencies default — Postgres <15 lacks
-- NULLS NOT DISTINCT, so the wildcard key lives behind a partial index.
CREATE UNIQUE INDEX IF NOT EXISTS idx_account_role_mappings_default
    ON account_role_mappings (book_id, account_role) WHERE currency IS NULL;
CREATE INDEX IF NOT EXISTS idx_account_role_mappings_book
    ON account_role_mappings (book_id, account_role, priority);

-- ---------------------------------------------------------------------------
-- Legacy contact map — the deterministic, forever-stable claim (P11
-- pattern): every contacts.id resolves to a party_id, append-only.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS legacy_contact_map (
    legacy_contact_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    mapped_by VARCHAR(15) NOT NULL,
    mapped_command_id UUID NOT NULL,
    mapped_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    CHECK (mapped_by IN ('EXPLICIT', 'IMPORT'))
);
CREATE INDEX IF NOT EXISTS idx_legacy_contact_map_party
    ON legacy_contact_map (party_id);

DROP TRIGGER IF EXISTS legacy_contact_map_append_only ON legacy_contact_map;
CREATE TRIGGER legacy_contact_map_append_only BEFORE UPDATE OR DELETE
    ON legacy_contact_map
    FOR EACH ROW EXECUTE FUNCTION commercial_append_only();
