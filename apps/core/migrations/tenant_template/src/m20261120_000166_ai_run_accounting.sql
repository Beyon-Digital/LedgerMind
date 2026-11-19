-- Phase 2e-2 (requirement 5.1): every run records what actually served it and
-- what it cost in tokens.
--
-- `provider_id` and `model_id` stay the client's selector: `model_id` is set
-- when the run starts and re-read on every execution, so an "auto" run (NULL)
-- follows the current default on resume. Accounting therefore goes into its
-- own first-writer columns, which nothing reads back to choose a model.
-- `tokens_used` stays the budgeted total; the split is additive.
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS effective_provider_id VARCHAR(63);
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS effective_model_id VARCHAR(127);
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS prompt_tokens BIGINT NOT NULL DEFAULT 0;
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS completion_tokens BIGINT NOT NULL DEFAULT 0;

-- Windowed usage reads: the per-workspace rollup over runs, and the eval
-- series and rolling token ceiling over eval runs. Plain CREATE INDEX: the
-- template applier runs inside an outer transaction.
CREATE INDEX IF NOT EXISTS ix_ai_runs_started_at ON ai_runs (started_at);
CREATE INDEX IF NOT EXISTS ix_agent_eval_runs_created ON agent_eval_runs (created_utc);
