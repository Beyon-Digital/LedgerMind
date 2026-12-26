-- Bringing a client's books in from another product: the files, what was read
-- from them, and what a person decided. What was posted is in opening_batches.
CREATE TABLE IF NOT EXISTS client_imports (
    import_id     UUID PRIMARY KEY,
    entity_id     UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    book_id       UUID NOT NULL REFERENCES books (id),
    source        VARCHAR(16) NOT NULL
                  CHECK (source IN ('TALLY', 'ZOHO', 'QUICKBOOKS', 'OTHER')),
    -- The trial balance and the open items are as at the end of this day.
    as_of_date    DATE NOT NULL,
    state         VARCHAR(16) NOT NULL DEFAULT 'OPEN'
                  CHECK (state IN ('OPEN', 'POSTING', 'POSTED', 'REVERSING', 'REVERSED',
                                   'DISCARDED')),
    -- Moves with every change to the import, its files or its choices.
    version       INTEGER NOT NULL DEFAULT 1,
    -- The plan the person approved, and who they are.
    plan_digest   CHAR(64),
    asked_by      UUID,
    asked_reason  VARCHAR(500),
    -- Why the last posting or reversal did not happen, in words.
    problem       VARCHAR(1000),
    batch_id      UUID REFERENCES opening_batches (batch_id),
    lease_until   TIMESTAMPTZ,
    created_by    UUID NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (state NOT IN ('POSTED', 'REVERSING', 'REVERSED') OR batch_id IS NOT NULL),
    CHECK (state NOT IN ('POSTING', 'REVERSING') OR asked_by IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS client_imports_newest ON client_imports (created_at DESC, import_id);

CREATE TABLE IF NOT EXISTS client_import_files (
    file_id         UUID PRIMARY KEY,
    import_id       UUID NOT NULL REFERENCES client_imports (import_id),
    media_object_id UUID NOT NULL REFERENCES media_objects (id),
    checksum        VARCHAR(64) NOT NULL,
    name            VARCHAR(255) NOT NULL,
    -- What the file holds.
    role            VARCHAR(16) NOT NULL
                    CHECK (role IN ('MASTERS', 'ACCOUNTS', 'TRIAL_BALANCE', 'CUSTOMERS',
                                    'VENDORS', 'OPEN_INVOICES', 'OPEN_BILLS')),
    state           VARCHAR(8) NOT NULL DEFAULT 'WAITING'
                    CHECK (state IN ('WAITING', 'READ', 'FAILED')),
    -- What was found: headings, first rows, suggested columns.
    layout          JSONB NOT NULL DEFAULT '{}'::jsonb,
    -- What the person set: columns, day or month first, the sign of a debit.
    settings        JSONB NOT NULL DEFAULT '{}'::jsonb,
    confirmed       BOOLEAN NOT NULL DEFAULT FALSE,
    -- Rows that could not be used and rows passed over, in words.
    problems        JSONB NOT NULL DEFAULT '[]'::jsonb,
    skipped         JSONB NOT NULL DEFAULT '[]'::jsonb,
    row_count       INTEGER NOT NULL DEFAULT 0,
    lease_until     TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (import_id, checksum, role)
);

CREATE TABLE IF NOT EXISTS client_import_rows (
    file_id  UUID NOT NULL REFERENCES client_import_files (file_id) ON DELETE CASCADE,
    ordinal  INTEGER NOT NULL,
    kind     VARCHAR(8) NOT NULL CHECK (kind IN ('ACCOUNT', 'BALANCE', 'PARTY', 'ITEM')),
    data     JSONB NOT NULL,
    PRIMARY KEY (file_id, ordinal)
);

CREATE TABLE IF NOT EXISTS client_import_choices (
    import_id  UUID NOT NULL REFERENCES client_imports (import_id),
    kind       VARCHAR(8) NOT NULL CHECK (kind IN ('ACCOUNT', 'PARTY')),
    source_key VARCHAR(300) NOT NULL,
    choice     JSONB NOT NULL,
    chosen_by  UUID NOT NULL,
    chosen_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (import_id, kind, source_key)
);
