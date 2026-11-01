\set ON_ERROR_STOP on
-- Run ONLY against a newly created, disposable pymono_ledger_synthetic database.
-- Required psql variables: run_id, client_id, issuer, redirect_uri, resource, channels_json.
-- No user, role, credential, signing key, or authentication session is seeded.
BEGIN;
DO $$
BEGIN
  IF current_database() !~ '^pymono_ledger_synthetic_[a-f0-9]{32}$' THEN
    RAISE EXCEPTION 'Refusing a non-synthetic database';
  END IF;
  -- Pinned migration m20261008_000012 runs identity/backfill.rs:64-103.
  -- Even an empty database gets exactly this platform account/home boundary.
  -- Audit genesis and country-routing defaults are also migration-owned.
  IF (SELECT count(*) FROM customer_accounts) <> 1
     OR NOT EXISTS (
       SELECT 1 FROM customer_accounts
       WHERE id = '00000000-0000-5000-8000-000000000001'::uuid
         AND name = 'Nyaay Platform' AND slug = 'nyaay-platform' AND status = 'active'
         AND billing_email IS NULL AND support_email IS NULL
         AND default_redirect_url IS NULL AND admins_view_billing = false
     )
     OR (SELECT count(*) FROM identity_environments) <> 1
     OR NOT EXISTS (
       SELECT 1 FROM identity_environments
       WHERE account_id = '00000000-0000-5000-8000-000000000001'::uuid
         AND kind = 'prod' AND slug = 'default' AND status = 'active'
     )
     OR (SELECT count(*) FROM identity_directories) <> 1
     OR NOT EXISTS (
       SELECT 1 FROM identity_directories d
       JOIN identity_environments e ON e.id = d.environment_id
       WHERE e.account_id = '00000000-0000-5000-8000-000000000001'::uuid
         AND d.slug = 'default' AND d.status = 'active'
         AND d.issuer IS NULL AND d.issuer_status = 'unregistered'
     ) THEN
    RAISE EXCEPTION 'Refusing identity state beyond the pinned migration platform baseline';
  END IF;
  IF EXISTS (SELECT 1 FROM oauth_clients) OR EXISTS (SELECT 1 FROM users)
     OR EXISTS (SELECT 1 FROM auth_sessions) OR EXISTS (SELECT 1 FROM browser_sessions)
     OR EXISTS (SELECT 1 FROM customer_applications) OR EXISTS (SELECT 1 FROM customer_members)
     OR EXISTS (SELECT 1 FROM usage_wallets) OR EXISTS (SELECT 1 FROM otp_challenges)
     OR EXISTS (SELECT 1 FROM identity_principals) OR EXISTS (SELECT 1 FROM principal_identifiers)
     OR EXISTS (SELECT 1 FROM principal_subject_maps)
     OR EXISTS (SELECT 1 FROM identity_organizations) OR EXISTS (SELECT 1 FROM identity_org_members) THEN
    RAISE EXCEPTION 'Refusing to seed an existing identity dataset';
  END IF;
END $$;
WITH account AS (
  INSERT INTO customer_accounts (id, name, slug, status)
  VALUES (gen_random_uuid(), 'Synthetic LedgerMind', 'ledger-synthetic-' || :'run_id', 'active')
  RETURNING id
), application AS (
  INSERT INTO customer_applications (id, account_id, name, slug, status, branding, channel_status)
  SELECT gen_random_uuid(), id, 'LedgerMind Synthetic', 'ledger-synthetic-' || :'run_id',
    'active', '{}'::jsonb, :'channels_json'::jsonb FROM account
  RETURNING id, account_id
), wallet AS (
  INSERT INTO usage_wallets (id, account_id, available_balance, reserved_balance, version, is_first_party)
  SELECT gen_random_uuid(), id, 20, 0, 0, false FROM account
  RETURNING id
), environment AS (
  INSERT INTO identity_environments (id, account_id, kind, slug, status)
  SELECT gen_random_uuid(), id, 'dev', 'ledger-synthetic-' || :'run_id', 'active' FROM account
  RETURNING id
), directory AS (
  INSERT INTO identity_directories (id, environment_id, slug, status, issuer, issuer_status)
  SELECT gen_random_uuid(), id, 'ledger-synthetic-' || :'run_id', 'active', :'issuer', 'registered'
  FROM environment RETURNING id, environment_id
)
INSERT INTO oauth_clients (
  id, client_id, client_secret_hash, name, allowed_scopes, redirect_uris, is_active,
  application_type, issuer, allowed_resources, owner_account_id, application_id,
  environment_id, directory_id, compat_adapters, token_endpoint_auth_method,
  grant_types, response_types, introspection_enabled, introspection_permission_namespaces,
  otp_broker_enabled, otp_backend_only
)
SELECT gen_random_uuid(), :'client_id', '!public-pkce-unused', 'LedgerMind Synthetic',
  ARRAY['openid','profile','email','ledger:read','ledger:write','tax:read','tax:write',
    'media:read','media:write','workspace:read','workspace:write','invoice:approve','copilot:write']::varchar[],
  ARRAY[:'redirect_uri']::varchar[], true, 'native', :'issuer', ARRAY[:'resource']::varchar[],
  application.account_id, application.id, directory.environment_id, directory.id,
  ARRAY[]::varchar[], 'none', ARRAY['authorization_code','refresh_token']::varchar[],
  ARRAY['code']::varchar[], false, ARRAY[]::varchar[], false, false
FROM application CROSS JOIN directory
RETURNING client_id, application_type, token_endpoint_auth_method, grant_types, compat_adapters;
COMMIT;
