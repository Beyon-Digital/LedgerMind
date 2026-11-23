-- Allow the `anthropic_messages` wire (POST {endpoint}/v1/messages) on
-- global_catalog.ai_providers. Idempotent: the check is dropped and re-added.
ALTER TABLE global_catalog.ai_providers
    DROP CONSTRAINT IF EXISTS ck_ai_providers_wire_api;
ALTER TABLE global_catalog.ai_providers
    ADD CONSTRAINT ck_ai_providers_wire_api
    CHECK (wire_api IN ('chat_completions', 'responses', 'anthropic_messages'));
