-- Finance OS temporal reporting (X03 — §15.2) — per-tenant snapshot
-- manifest store. Applied with SET LOCAL search_path to the tenant
-- schema; all names intentionally unqualified and idempotent.
--
-- Design contract:
--  * temporal_snapshot_manifests is strictly append-only: a manifest is
--    an immutable version row recording the two clocks (accounting
--    cutoff + per-book commit watermark) under which one report picture
--    was produced. UPDATE/DELETE are trigger-rejected.
--  * manifest_id is derived from the canonical content digest — two
--    captures observing identical facts dedupe to the same row
--    (recorded_at/pg_snapshot/created_* are provenance of the first
--    capture, not manifest identity).
--  * Nothing here is a mutation path into domain state: the table holds
--    read-side artifacts only.

CREATE TABLE IF NOT EXISTS temporal_snapshot_manifests (
    manifest_id         UUID         PRIMARY KEY,
    entity_id           UUID         NOT NULL
                        REFERENCES legal_entity_profile(entity_id),
    -- Which report picture this manifest anchors (e.g.
    -- 'temporal.account_activity', 'temporal.journal_lines').
    report_kind         VARCHAR(63)  NOT NULL,
    spec_version        VARCHAR(63)  NOT NULL,
    -- Accounting clock: effective-date window (from < accounting_date <= cutoff).
    window_from         DATE         NULL,
    accounting_cutoff   DATE         NOT NULL,
    -- Recorded clock: wall-clock instant + per-book commit watermark.
    recorded_at         TIMESTAMPTZ  NOT NULL,
    -- [{"book_id": "...", "head": N}] — head_seq <= head is the
    -- commit-order bound (book_heads.head, never MAX(sequence)).
    recorded_heads      JSONB        NOT NULL,
    -- Informational MVCC vector at capture (xmin:xmax:[xip]).
    pg_snapshot         TEXT         NOT NULL,
    -- [{"book_id","code","kind","lifecycle","version"}] — the book set.
    books               JSONB        NOT NULL,
    -- ["USD", ...] — distinct line currencies in scope at capture.
    currencies          JSONB        NOT NULL,
    -- {"functional_currency","profile_version","country_pack_version","entity_version"}
    policy_versions     JSONB        NOT NULL,
    -- {"finance.posting":"...","finance.temporal":"..."} — projection
    -- contract versions the picture was folded under.
    projection_versions JSONB        NOT NULL,
    -- {"books":[{book_id,earliest_posted_date,latest_posted_date,journal_count}],
    --  "unresolved_legacy":N,"status":"COMPLETE|PARTIAL_HISTORY"}
    coverage            JSONB        NOT NULL,
    content_digest      VARCHAR(64)  NOT NULL,
    created_by_kind     VARCHAR(31)  NOT NULL,
    created_by_id       UUID         NOT NULL,
    created_at          TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    CHECK (report_kind <> ''),
    CHECK (window_from IS NULL OR window_from <= accounting_cutoff)
);
CREATE INDEX IF NOT EXISTS idx_temporal_manifests_entity
    ON temporal_snapshot_manifests (entity_id, report_kind, created_at DESC);

-- ---------------------------------------------------------------------------
-- Append-only guard — a manifest is an immutable version row.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION temporal_manifests_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:temporal_snapshot_manifests';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS temporal_manifests_no_update ON temporal_snapshot_manifests;
CREATE TRIGGER temporal_manifests_no_update BEFORE UPDATE ON temporal_snapshot_manifests
    FOR EACH ROW EXECUTE FUNCTION temporal_manifests_append_only();

DROP TRIGGER IF EXISTS temporal_manifests_no_delete ON temporal_snapshot_manifests;
CREATE TRIGGER temporal_manifests_no_delete BEFORE DELETE ON temporal_snapshot_manifests
    FOR EACH ROW EXECUTE FUNCTION temporal_manifests_append_only();
