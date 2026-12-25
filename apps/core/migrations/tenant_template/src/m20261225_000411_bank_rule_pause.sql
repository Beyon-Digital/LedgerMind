-- Switching a bank rule off and on again (spec bank-rules 3.6) without
-- archiving it, which is final. Every existing rule stays on.
ALTER TABLE bank_rules ADD COLUMN IF NOT EXISTS paused BOOLEAN NOT NULL DEFAULT FALSE;
