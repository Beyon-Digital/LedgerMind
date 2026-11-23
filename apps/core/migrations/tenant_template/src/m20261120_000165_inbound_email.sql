-- Phase 2c-9: email-in as a document source.
--
-- A route is the secret part of a workspace's email-in address
-- (`<base>+<token>@<domain>`). One ACTIVE route per entity; rotating retires
-- the old one, so mail to a retired address is refused and audited. A sender
-- is an address a person with evidence:manage attested for that entity: only
-- mail From an ACTIVE sender that also passed an aligned DKIM or SPF check is
-- registered. Removing a sender keeps the row (status REMOVED) and adding it
-- again reactivates the same row; every change is a command with its own
-- receipt and audit row.
CREATE TABLE IF NOT EXISTS inbound_email_routes (
    route_id   UUID PRIMARY KEY,
    entity_id  UUID NOT NULL,
    token      VARCHAR(32) NOT NULL,
    status     VARCHAR(10) NOT NULL DEFAULT 'ACTIVE',
    created_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    retired_by UUID,
    retired_at TIMESTAMPTZ,
    CONSTRAINT uq_inbound_email_routes_token UNIQUE (token),
    CONSTRAINT ck_inbound_email_routes_token CHECK (token ~ '^[0-9a-f]{32}$'),
    CONSTRAINT ck_inbound_email_routes_status CHECK (
        (status = 'ACTIVE' AND retired_at IS NULL AND retired_by IS NULL)
        OR (status = 'RETIRED' AND retired_at IS NOT NULL AND retired_by IS NOT NULL)
    )
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_inbound_email_routes_active
    ON inbound_email_routes (entity_id)
    WHERE status = 'ACTIVE';

CREATE TABLE IF NOT EXISTS inbound_email_senders (
    sender_id          UUID PRIMARY KEY,
    entity_id          UUID NOT NULL,
    address_normalized VARCHAR(254) NOT NULL,
    status             VARCHAR(10) NOT NULL DEFAULT 'ACTIVE',
    added_by           UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    removed_by         UUID,
    removed_at         TIMESTAMPTZ,
    row_version        INT NOT NULL DEFAULT 1,
    CONSTRAINT uq_inbound_email_senders UNIQUE (entity_id, address_normalized),
    CONSTRAINT ck_inbound_email_senders_address CHECK (
        address_normalized = lower(address_normalized)
        AND address_normalized LIKE '_%@_%'
    ),
    CONSTRAINT ck_inbound_email_senders_status CHECK (
        (status = 'ACTIVE' AND removed_at IS NULL AND removed_by IS NULL)
        OR (status = 'REMOVED' AND removed_at IS NOT NULL AND removed_by IS NOT NULL)
    )
);
