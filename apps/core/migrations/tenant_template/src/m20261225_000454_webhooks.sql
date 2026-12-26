-- Events sent to a workspace's other systems. A delivery is queued by the
-- trigger below, in the transaction of the command that caused it; its body is
-- made from the command's receipt when it is sent.
CREATE TABLE IF NOT EXISTS webhook_endpoints (
    id            UUID PRIMARY KEY,
    url           VARCHAR(2048) NOT NULL,
    description   VARCHAR(200),
    events        TEXT[] NOT NULL,
    -- `events` as command operations, which is what the trigger compares.
    operations    TEXT[] NOT NULL,
    status        VARCHAR(16) NOT NULL DEFAULT 'ACTIVE'
                  CHECK (status IN ('ACTIVE', 'PAUSED', 'REMOVED')),
    -- NULL once removed.
    secret_sealed BYTEA,
    secret_nonce  BYTEA,
    version       INTEGER NOT NULL DEFAULT 1,
    created_by    UUID NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((status = 'REMOVED') = (secret_sealed IS NULL)),
    CHECK ((secret_sealed IS NULL) = (secret_nonce IS NULL))
);

CREATE TABLE IF NOT EXISTS webhook_deliveries (
    id              UUID PRIMARY KEY,
    endpoint_id     UUID NOT NULL REFERENCES webhook_endpoints (id),
    -- NULL for a test the owner sent.
    command_id      UUID,
    operation       VARCHAR(128) NOT NULL,
    state           VARCHAR(16) NOT NULL DEFAULT 'PENDING'
                    CHECK (state IN ('PENDING', 'DELIVERED', 'DEAD')),
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    lease_until     TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at     TIMESTAMPTZ,
    UNIQUE (endpoint_id, command_id)
);
CREATE INDEX IF NOT EXISTS webhook_deliveries_due
    ON webhook_deliveries (next_attempt_at) WHERE state = 'PENDING';
CREATE INDEX IF NOT EXISTS webhook_deliveries_newest
    ON webhook_deliveries (created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS webhook_attempts (
    id          UUID PRIMARY KEY,
    delivery_id UUID NOT NULL REFERENCES webhook_deliveries (id) ON DELETE CASCADE,
    at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- NULL when nothing answered.
    http_status INTEGER,
    error       VARCHAR(200),
    took_ms     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS webhook_attempts_delivery ON webhook_attempts (delivery_id, at);

CREATE OR REPLACE FUNCTION webhook_queue() RETURNS trigger AS $$
BEGIN
    INSERT INTO webhook_deliveries (id, endpoint_id, command_id, operation)
    SELECT md5(e.id::text || NEW.command_id::text)::uuid, e.id, NEW.command_id, NEW.operation
      FROM webhook_endpoints e
     WHERE e.status = 'ACTIVE' AND NEW.operation = ANY (e.operations)
    ON CONFLICT DO NOTHING;
    RETURN NULL;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS webhook_queue ON command_receipts;
CREATE TRIGGER webhook_queue
    AFTER UPDATE OF state ON command_receipts
    FOR EACH ROW WHEN (NEW.state = 'SUCCEEDED' AND OLD.state IS DISTINCT FROM NEW.state)
    EXECUTE FUNCTION webhook_queue();
