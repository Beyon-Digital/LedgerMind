-- Party merge and duplicate detection (roadmap Phase 4, spec party-item-data
-- requirements 3.1 to 3.6). Forward-only and additive.
--
-- * `party_aliases` records that a merged-away party id now resolves to a
--   surviving party. It is append-only: a merge is never undone by editing it,
--   and no posted document, journal line, open item or snapshot is touched.
-- * `party_name_key(text)` is the single definition of a "normalized name":
--   lower case, `&` read as "and", common legal suffixes dropped, everything
--   but letters and digits collapsed to single spaces. Storage never holds it;
--   queries and the expression index call it, so there is nothing to backfill
--   or to drift.
-- * Lookup indexes for tax number and email duplicates.

CREATE OR REPLACE FUNCTION party_name_key(t text) RETURNS text
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE
        WHEN folded = '' THEN btrim(regexp_replace(lower(COALESCE(t, '')), '[^a-z0-9]+', ' ', 'g'))
        ELSE folded
    END
    FROM (
        SELECT btrim(regexp_replace(
                   regexp_replace(
                       regexp_replace(lower(COALESCE(t, '')), '&', ' and ', 'g'),
                       '\m(private|pvt|limited|ltd|llp|llc|inc|incorporated|corp|corporation|co|company|plc|gmbh|pte)\M',
                       ' ', 'g'),
                   '[^a-z0-9]+', ' ', 'g')) AS folded
    ) f
$$;

CREATE TABLE IF NOT EXISTS party_aliases (
    alias_party_id UUID PRIMARY KEY REFERENCES parties (party_id),
    target_party_id UUID NOT NULL REFERENCES parties (party_id),
    entity_id UUID NOT NULL,
    merged_command_id UUID NOT NULL,
    merged_by_kind VARCHAR(24) NOT NULL,
    merged_by_id UUID NOT NULL,
    merged_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (alias_party_id <> target_party_id)
);
CREATE INDEX IF NOT EXISTS idx_party_aliases_target
    ON party_aliases (target_party_id);

DROP TRIGGER IF EXISTS party_aliases_guard ON party_aliases;
CREATE TRIGGER party_aliases_guard BEFORE UPDATE OR DELETE ON party_aliases
    FOR EACH ROW EXECUTE FUNCTION commercial_append_only();

-- The surviving party for an id: itself, or the end of its alias chain.
CREATE OR REPLACE FUNCTION resolve_party(p uuid) RETURNS uuid
LANGUAGE sql STABLE AS $$
    WITH RECURSIVE chain(id, depth) AS (
        SELECT p, 0
        UNION ALL
        SELECT a.target_party_id, chain.depth + 1
        FROM party_aliases a JOIN chain ON a.alias_party_id = chain.id
        WHERE chain.depth < 32
    )
    SELECT id FROM chain ORDER BY depth DESC LIMIT 1
$$;

-- A party and every id merged into it (directly or through a chain): what a
-- party-scoped read matches so history under a merged-away id still shows.
CREATE OR REPLACE FUNCTION party_family(p uuid) RETURNS SETOF uuid
LANGUAGE sql STABLE AS $$
    WITH RECURSIVE fam(id) AS (
        SELECT resolve_party(p)
        UNION
        SELECT a.alias_party_id FROM party_aliases a JOIN fam ON a.target_party_id = fam.id
    )
    SELECT id FROM fam
$$;

CREATE INDEX IF NOT EXISTS idx_parties_name_key
    ON parties (entity_id, (party_name_key(display_name)));
CREATE INDEX IF NOT EXISTS idx_party_tax_identities_value
    ON party_tax_identities (entity_id, identity_value);
CREATE INDEX IF NOT EXISTS idx_party_channels_email
    ON party_contact_channels (entity_id, (lower(channel_value)))
    WHERE channel = 'EMAIL';
