-- Phase 3c (requirement 1.4): a journal is reversed at most once.
--
-- `book_journals.reversal_of` has existed since the posting tables but was
-- always NULL; `journal.reverse` is the first writer. A partial unique index
-- makes "reversed at most once" a property of the stored rows rather than of
-- the command's own pre-check: two concurrent reversals of one journal cannot
-- both commit, whichever keys they use. Journals that are not reversals carry
-- NULL and are outside the index. Plain CREATE INDEX: the template applier
-- runs inside an outer transaction.
CREATE UNIQUE INDEX IF NOT EXISTS book_journals_reversal_once
    ON book_journals (book_id, reversal_of)
    WHERE reversal_of IS NOT NULL;
