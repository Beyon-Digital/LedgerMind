#!/usr/bin/env python3
"""Register prerequisite worker identity for an HTTP-created synthetic entity.

No job/evidence/document/accounting action is seeded here. The worker processes
only API-enqueued work. This mirrors register_service_principal's two catalog
rows because the application has no HTTP service-principal registration route.
"""
import argparse
import json
import subprocess
import uuid

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("tenant_id", type=uuid.UUID)
parser.add_argument("entity_id", type=uuid.UUID)
parser.add_argument("--bank-import", action="store_true",
                    help="Grant ledger:write to process synthetic bank imports as well as media")
args = parser.parse_args()
principal = uuid.uuid4()
tenant, entity = str(args.tenant_id), str(args.entity_id)
scopes = ["ledger:read", "media:read", "media:write"]
if args.bank_import:
    scopes.append("ledger:write")
scope_sql = "ARRAY[" + ",".join("'" + scope + "'" for scope in scopes) + "]"
# UUID parsing above confines all interpolated identifiers. Never accept SQL.
sql = f"""
BEGIN;
DO $guard$ BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM global_catalog.legal_entity_directory
    WHERE entity_id = '{entity}'::uuid AND tenant_id = '{tenant}'::uuid
      AND status = 'ACTIVE' AND (
        display_name LIKE 'Synthetic Ledger Studio %' OR display_name LIKE 'Synthetic browser %'
      )
  ) THEN RAISE EXCEPTION 'worker fixture requires an exact active synthetic entity'; END IF;
END $guard$;
INSERT INTO global_catalog.service_principals
  (id, entity_id, tenant_id, display_name, granted_capabilities, credential_ref)
VALUES ('{principal}', '{entity}', '{tenant}', 'Synthetic studio E2E worker',
  {scope_sql}, 'fixture:ledger-studio-worker');
INSERT INTO global_catalog.entity_memberships
  (entity_id, service_principal_id, role, granted_scopes)
VALUES ('{entity}', '{principal}', 'DATA_ENTRY', {scope_sql});
COMMIT;
"""
subprocess.run([
    "docker", "exec", "-i", "ledgermind-dev-postgres", "psql", "--no-psqlrc",
    "-U", "postgres", "-d", "ledger_studio_catalog", "-v", "ON_ERROR_STOP=1", "-qAt",
], input=sql, text=True, check=True, capture_output=True)
print(json.dumps({"principal_id": str(principal), "tenant_id": tenant, "entity_id": entity,
                  "scopes": scopes}))
