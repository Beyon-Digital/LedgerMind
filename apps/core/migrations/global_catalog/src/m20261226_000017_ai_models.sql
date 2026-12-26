-- The AI model catalogue: one row per provider and model, as the vendor names
-- it. Discovery writes into it; an operator publishes, hides and edits rows.
--
-- The models a provider PUBLISHES stay exactly `ai_providers.model_ids`, in
-- that order: that array is what every process already adopts through
-- `admin::lm_sync`, and what a run's `model_id` is checked against. The trigger
-- below keeps `ai_models.published` equal to membership of that array for
-- every writer (the admin API, the environment seed, a fixture), and gives
-- every listed id a catalogue row so a price can be set on it.
--
-- Rows are never deleted by the application: a model the vendor stops listing
-- is marked `retired_at`. Deleting a provider removes its catalogue rows; the
-- price history (`ai_model_prices`) has no foreign key and stays.
--
-- Additive and re-runnable (IF NOT EXISTS / OR REPLACE / guarded backfill), so
-- the frozen golden schema fixtures stay a strict subset.

CREATE TABLE IF NOT EXISTS global_catalog.ai_models (
    id UUID PRIMARY KEY,
    provider_id UUID NOT NULL
        REFERENCES global_catalog.ai_providers (id) ON DELETE CASCADE,
    model_id TEXT NOT NULL
        CHECK (length(model_id) BETWEEN 1 AND 127 AND model_id !~ '\s'),
    label TEXT NOT NULL CHECK (length(btrim(label)) BETWEEN 1 AND 200),
    owned_by TEXT CHECK (owned_by IS NULL OR length(owned_by) <= 120),
    vendor_created_at TIMESTAMPTZ,
    context_window INTEGER,
    max_output_tokens INTEGER,
    capabilities JSONB NOT NULL DEFAULT '{}'::jsonb,
    source TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('discovery', 'manual')),
    published BOOLEAN NOT NULL DEFAULT FALSE,
    first_seen_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen_at TIMESTAMPTZ,
    retired_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT ux_ai_models_provider_model UNIQUE (provider_id, model_id),
    CONSTRAINT ck_ai_models_limits CHECK (
        (max_output_tokens IS NULL OR max_output_tokens BETWEEN 16 AND 1000000)
        AND (context_window IS NULL OR context_window BETWEEN 1024 AND 10000000)
        AND (max_output_tokens IS NULL OR context_window IS NULL
             OR max_output_tokens <= context_window)
        AND jsonb_typeof(capabilities) = 'object'
    ),
    -- A retired model is never published.
    CONSTRAINT ck_ai_models_retired_unpublished CHECK (retired_at IS NULL OR NOT published)
);

CREATE INDEX IF NOT EXISTS idx_ai_models_provider_published
    ON global_catalog.ai_models (provider_id, published);

-- Keep the catalogue equal to the provider's published list. The id is an
-- opaque UUID made from md5 so the function needs no extension.
CREATE OR REPLACE FUNCTION global_catalog.sync_ai_models_from_provider()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO global_catalog.ai_models AS m
        (id, provider_id, model_id, label, source, published)
    SELECT md5(NEW.id::text || ':' || listed.model_id || ':' || random()::text
               || clock_timestamp()::text)::uuid,
           NEW.id, listed.model_id, listed.model_id, 'manual', TRUE
    FROM (SELECT DISTINCT raw AS model_id FROM unnest(NEW.model_ids) AS raw) AS listed
    WHERE length(listed.model_id) BETWEEN 1 AND 127 AND listed.model_id !~ '\s'
    ON CONFLICT (provider_id, model_id) DO UPDATE
        SET published = TRUE, retired_at = NULL, updated_at = NOW()
        WHERE NOT m.published OR m.retired_at IS NOT NULL;
    UPDATE global_catalog.ai_models
       SET published = FALSE, updated_at = NOW()
     WHERE provider_id = NEW.id
       AND published
       AND NOT (model_id = ANY (NEW.model_ids));
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS ai_providers_sync_models ON global_catalog.ai_providers;
CREATE TRIGGER ai_providers_sync_models
    AFTER INSERT OR UPDATE OF model_ids ON global_catalog.ai_providers
    FOR EACH ROW EXECUTE FUNCTION global_catalog.sync_ai_models_from_provider();

-- Existing providers: every model they list today is a published, hand-added
-- catalogue row.
INSERT INTO global_catalog.ai_models (id, provider_id, model_id, label, source, published)
SELECT md5(p.id::text || ':' || listed.model_id || ':' || random()::text
           || clock_timestamp()::text)::uuid,
       p.id, listed.model_id, listed.model_id, 'manual', TRUE
FROM global_catalog.ai_providers p
CROSS JOIN LATERAL (SELECT DISTINCT raw AS model_id FROM unnest(p.model_ids) AS raw) AS listed
WHERE length(listed.model_id) BETWEEN 1 AND 127 AND listed.model_id !~ '\s'
ON CONFLICT (provider_id, model_id) DO NOTHING;
