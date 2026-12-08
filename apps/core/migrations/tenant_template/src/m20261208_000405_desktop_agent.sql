-- Desktop agent (ADR-0016): paired devices, client-executed tool calls and
-- device schedules. Additive only.

CREATE TABLE IF NOT EXISTS ai_devices (
    id UUID PRIMARY KEY,
    owner_user_id UUID NOT NULL,
    name VARCHAR(80) NOT NULL,
    platform VARCHAR(31) NOT NULL,
    token_sha256 CHAR(64) NOT NULL,
    allowed_folders JSONB NOT NULL DEFAULT '[]'::jsonb,
    allowed_sites JSONB NOT NULL DEFAULT '[]'::jsonb,
    paired_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_ai_devices_owner ON ai_devices(owner_user_id, paired_at DESC);

CREATE TABLE IF NOT EXISTS ai_device_schedules (
    id UUID PRIMARY KEY,
    owner_user_id UUID NOT NULL,
    device_id UUID NOT NULL REFERENCES ai_devices(id) ON DELETE CASCADE,
    name VARCHAR(80) NOT NULL,
    instruction TEXT NOT NULL,
    hour_utc SMALLINT NOT NULL CHECK (hour_utc BETWEEN 0 AND 23),
    minute_utc SMALLINT NOT NULL CHECK (minute_utc BETWEEN 0 AND 59),
    -- ISO weekdays, 1 is Monday.
    weekdays JSONB NOT NULL,
    state VARCHAR(7) NOT NULL DEFAULT 'ACTIVE' CHECK (state IN ('ACTIVE', 'PAUSED')),
    next_due_at TIMESTAMPTZ NOT NULL,
    last_run_id UUID,
    activated_by_user_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_ai_device_schedules_due
    ON ai_device_schedules(next_due_at) WHERE state = 'ACTIVE';

ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS device_id UUID REFERENCES ai_devices(id);
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS device_schedule_id UUID;

CREATE TABLE IF NOT EXISTS ai_client_calls (
    id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES ai_runs(id) ON DELETE CASCADE,
    tool_call_id UUID NOT NULL REFERENCES ai_tool_calls(id) ON DELETE CASCADE,
    device_id UUID NOT NULL REFERENCES ai_devices(id),
    owner_user_id UUID NOT NULL,
    tool VARCHAR(63) NOT NULL,
    arguments JSONB NOT NULL,
    args_digest CHAR(64) NOT NULL,
    approval VARCHAR(7) NOT NULL CHECK (approval IN ('free', 'ask')),
    state VARCHAR(15) NOT NULL DEFAULT 'pending' CHECK (
        state IN ('pending', 'approved', 'denied', 'completed', 'failed', 'expired', 'cancelled')
    ),
    -- What the person was shown when they decided.
    preview JSONB,
    decided_at TIMESTAMPTZ,
    result JSONB,
    -- The screenshot a result carried, replayed to the model while it is the latest.
    image BYTEA,
    image_type VARCHAR(31),
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_ai_client_calls_device
    ON ai_client_calls(device_id, created_at) WHERE state IN ('pending', 'approved');
CREATE INDEX IF NOT EXISTS idx_ai_client_calls_run ON ai_client_calls(run_id, created_at);
