-- Phase 2b PR-C: a chat run carries the agent profile it runs under. The
-- profile is chosen when the run starts and never taken from a client or a
-- payload afterwards; reach tools are offered, staged, approved and executed
-- only against the profile persisted here. NULL = no profile = no reach tools.
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS profile VARCHAR(63);
