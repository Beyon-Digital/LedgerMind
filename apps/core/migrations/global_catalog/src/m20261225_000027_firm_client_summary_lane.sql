-- Accounting firms, the client summary lane (.kiro/specs/accounting-firms,
-- task 6, requirements 4.2 to 4.4).
--
-- The worker fills `firm_client_summary` for every workspace a firm is
-- attached to. A workspace can owe and be owed in several currencies, so the
-- overdue totals also live per currency; the columns on the summary row keep
-- the workspace's functional currency.

-- When the client's next return is due (NULL until a filing calendar exists)
-- and when a person last changed its books.
ALTER TABLE global_catalog.firm_client_summary
    ADD COLUMN IF NOT EXISTS next_filing_date DATE,
    ADD COLUMN IF NOT EXISTS last_activity_at TIMESTAMPTZ;

-- `close_state` is words a screen can read: OPEN (no period is closed) or
-- CLOSED_TO:<YYYY-MM-DD> (the last day of the closed run of periods). Nothing
-- wrote the column before this revision, so clearing anything else loses no
-- fact.
UPDATE global_catalog.firm_client_summary
   SET close_state = NULL
 WHERE close_state IS NOT NULL
   AND close_state <> 'OPEN'
   AND close_state !~ '^CLOSED_TO:[0-9]{4}-[0-9]{2}-[0-9]{2}$';
ALTER TABLE global_catalog.firm_client_summary
    DROP CONSTRAINT IF EXISTS firm_client_summary_close_state_check;
ALTER TABLE global_catalog.firm_client_summary
    ADD CONSTRAINT firm_client_summary_close_state_check CHECK (
        close_state IS NULL
        OR close_state = 'OPEN'
        OR close_state ~ '^CLOSED_TO:[0-9]{4}-[0-9]{2}-[0-9]{2}$');

-- Overdue receivables and payables per currency: counts and exact totals,
-- never converted. Removed with the summary row.
CREATE TABLE IF NOT EXISTS global_catalog.firm_client_summary_currencies (
    tenant_id UUID NOT NULL
        REFERENCES global_catalog.firm_client_summary (tenant_id) ON DELETE CASCADE,
    currency VARCHAR(3) NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    receivables_overdue_count INTEGER NOT NULL DEFAULT 0 CHECK (receivables_overdue_count >= 0),
    receivables_overdue_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    payables_overdue_count INTEGER NOT NULL DEFAULT 0 CHECK (payables_overdue_count >= 0),
    payables_overdue_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    PRIMARY KEY (tenant_id, currency)
);
