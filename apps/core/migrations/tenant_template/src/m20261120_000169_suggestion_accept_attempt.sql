-- Phase 3e review: accepting an AI suggestion is a retryable act until it posts.
--
-- A suggestion is accepted through the governed gate under a deterministic
-- execution identity, so a crash after the journal posted replays that run
-- instead of posting twice. The gate records every outcome durably under that
-- identity, including a denial, a failure and a hold for an eligible approver,
-- and replays the recorded outcome (to the same actor only) without judging
-- anything again. So an attempt that did not post is spent: it can never be
-- retried under its own identity, by the same person after the cause is fixed
-- or by an authorised colleague.
--
-- `accept_attempt` counts the spent attempts. The execution identity is derived
-- from it, so the next accept is a real new attempt and only a crash replays the
-- attempt in flight. It changes only under the suggestion's row lock, and the
-- suggestion's status is still the only record of whether it was decided.
ALTER TABLE ai_suggestions
    ADD COLUMN IF NOT EXISTS accept_attempt INTEGER NOT NULL DEFAULT 0;
