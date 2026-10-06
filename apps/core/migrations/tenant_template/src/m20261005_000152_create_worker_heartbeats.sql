-- HC05 — worker fleet heartbeats. One row per (worker, tenant) written
-- through the same tenant-scoped route the claims use, so a fresh beat
-- attests reachability AND substrate compatibility (the write fails when
-- the DDL is absent/drifted); readiness = a recent RUNNING beat at the
-- expected `substrate_epoch`. HTTP health alone is not finance
-- readiness.
CREATE TABLE IF NOT EXISTS worker_heartbeats (
    worker_id       VARCHAR(128) NOT NULL,
    tenant_id       UUID NOT NULL,
    -- The jobs-substrate contract epoch the writer was built against
    -- (jobs::host::WORKER_SCHEMA_EPOCH).
    substrate_epoch INT NOT NULL,
    state           VARCHAR(16) NOT NULL,   -- RUNNING|DRAINING|STOPPED
    started_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_beat_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    pass_count      BIGINT NOT NULL DEFAULT 0,
    diag            JSONB NOT NULL DEFAULT '{}'::jsonb,
    PRIMARY KEY (worker_id, tenant_id)
);

CREATE INDEX IF NOT EXISTS idx_worker_heartbeats_tenant
    ON worker_heartbeats (tenant_id, last_beat_at);
