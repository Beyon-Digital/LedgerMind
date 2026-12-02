-- Per-answer actions in the Copilot chat: rating (thumbs up/down with an
-- optional comment) and retry (regenerate an answer).
--
-- `ai_message_feedback` holds one row per (assistant message, person). The
-- person rates as themselves and only for a conversation they own; the API
-- upserts the row, and clearing a rating deletes it. `rating` is -1 (down) or
-- 1 (up). The row follows its message: deleting the message (or the
-- conversation) deletes the feedback.
CREATE TABLE IF NOT EXISTS ai_message_feedback (
    message_id UUID        NOT NULL REFERENCES ai_messages(id) ON DELETE CASCADE,
    user_id    UUID        NOT NULL,
    rating     SMALLINT    NOT NULL CHECK (rating IN (-1, 1)),
    comment    TEXT        CHECK (comment IS NULL OR char_length(comment) <= 1000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (message_id, user_id)
);

-- A run records the user message it answers, and the run it re-answers when it
-- is a retry. A retry run does not insert a second user message: it points at
-- the original one, and the model's context ends at that message (earlier
-- answers to it stay in history but are not replayed to the model).
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS user_message_id UUID REFERENCES ai_messages(id) ON DELETE SET NULL;
ALTER TABLE ai_runs ADD COLUMN IF NOT EXISTS retry_of_run_id UUID REFERENCES ai_runs(id) ON DELETE SET NULL;

-- Existing runs: the user message a run created carries that run's id.
UPDATE ai_runs r
   SET user_message_id = m.id
  FROM (
        SELECT DISTINCT ON (run_id) run_id, id
          FROM ai_messages
         WHERE role = 'user' AND run_id IS NOT NULL
         ORDER BY run_id, created_at, id
       ) m
 WHERE m.run_id = r.id AND r.user_message_id IS NULL;
