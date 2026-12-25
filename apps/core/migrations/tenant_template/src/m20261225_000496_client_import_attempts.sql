-- How often reading a file was begun, so that one that stops its reader every
-- time ends as FAILED and is not tried for ever.
ALTER TABLE client_import_files
    ADD COLUMN IF NOT EXISTS attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0);
