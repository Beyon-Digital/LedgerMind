-- Whether the input tax of a purchase line may be claimed as credit, as it was
-- decided when the document issued (spec india-tax-depth, requirement 5.5).
-- Every column is null on output rows, on rows issued before this migration
-- and under a tax pack that lists no input-credit rules. The insert-only guard
-- on the table keeps them frozen.
ALTER TABLE commercial_line_taxes
    ADD COLUMN IF NOT EXISTS itc_eligibility VARCHAR(12)
        CHECK (itc_eligibility IS NULL
               OR itc_eligibility IN ('ELIGIBLE', 'INELIGIBLE', 'UNREVIEWED')),
    -- A statutory block, as opposed to a condition a person may satisfy.
    ADD COLUMN IF NOT EXISTS itc_blocked BOOLEAN,
    ADD COLUMN IF NOT EXISTS itc_rule_key VARCHAR(96),
    ADD COLUMN IF NOT EXISTS itc_reason VARCHAR(255),
    -- Keys of the rules that could have applied but lacked a fact.
    ADD COLUMN IF NOT EXISTS itc_unevaluated JSONB,
    ADD COLUMN IF NOT EXISTS itc_overridden BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS itc_override_reason VARCHAR(500);
