# LedgerMind — Audit Log Specification

> **Living document.** Update whenever audit schema, action types, or export format changes.

---

## Table of Contents

1. [Overview](#1-overview)
2. [Immutability Guarantees](#2-immutability-guarantees)
3. [Event Schema](#3-event-schema)
4. [Action Type Registry](#4-action-type-registry)
5. [AuditService API](#5-auditservice-api)
6. [eDiscovery Export](#6-ediscovery-export)
7. [Retention Policy](#7-retention-policy)
8. [GraphQL API](#8-graphql-api)
9. [Database Schema](#9-database-schema)
10. [Service Architecture](#10-service-architecture)
11. [Integration Checklist](#11-integration-checklist)

---

## 1. Overview

Every state-mutating action in LedgerMind is recorded in an **immutable audit log**. This log is the authoritative compliance trail for eDiscovery, regulatory audits, and debugging.

### Principles

- **Append-only** — no UPDATE or DELETE is ever issued against audit rows.
- **Comprehensive** — every service method that mutates state emits an audit event.
- **Org-scoped** — every event is tied to an `org_id`.
- **Actor-attributed** — every event records who performed the action.
- **Content-hashed** — payload is stored with a SHA-256 hash for tamper detection.
- **Credit-aware** — if a feature consumed credits, the cost is recorded.

---

## 2. Immutability Guarantees

Immutability is enforced at **two levels**:

### Database Level (Postgres Rules)

```sql
CREATE OR REPLACE RULE no_update_audit AS
  ON UPDATE TO immutable_audit_log DO INSTEAD NOTHING;

CREATE OR REPLACE RULE no_delete_audit AS
  ON DELETE TO immutable_audit_log DO INSTEAD NOTHING;
```

Attempts to UPDATE or DELETE audit rows are silently ignored by Postgres. This applies to all users including the application database user.

### Application Level

- `AuditService` exposes only `record()` — no `update()` or `delete()` methods.
- Audit-related API endpoints are read-only (no mutation endpoints that touch audit data).
- The application DB user does NOT have `UPDATE` or `DELETE` privileges on `immutable_audit_log` in production.

---

## 3. Event Schema

Every audit event has the following fields:

| Field | Type | Description |
|---|---|---|
| `id` | UUID | Primary key |
| `org_id` | UUID | Organisation that owns this event |
| `actor_id` | UUID (nullable) | User who performed the action; null for system events |
| `actor_email` | VARCHAR | Actor's email at time of event (denormalised for readability) |
| `action_type` | VARCHAR | Dot-separated action identifier (see registry below) |
| `resource_type` | VARCHAR | Type of resource acted upon (e.g., `invoice`, `message`) |
| `resource_id` | VARCHAR | ID of the affected resource |
| `payload_json` | JSONB | Action-specific payload (see per-action docs below) |
| `payload_hash` | VARCHAR | SHA-256 hex digest of `payload_json` |
| `credit_cost` | NUMERIC | Credits consumed by this action (0 if none) |
| `source_ip` | VARCHAR | Client IP address |
| `user_agent` | TEXT | HTTP User-Agent string |
| `occurred_at` | TIMESTAMPTZ | Timestamp when the action occurred (server time) |

---

## 4. Action Type Registry

Action types use dot-separated namespaces: `<domain>.<resource>.<verb>`.

### Authentication

| Action Type | Trigger |
|---|---|
| `auth.user.login` | Successful login |
| `auth.user.login_failed` | Failed login attempt |
| `auth.user.logout` | Explicit logout |
| `auth.user.token_refreshed` | Access token refreshed |
| `auth.user.otp_sent` | OTP sent |
| `auth.user.otp_verified` | OTP verified |
| `auth.user.password_changed` | Password change |

### Organisation & Users

| Action Type | Trigger |
|---|---|
| `org.created` | New org provisioned |
| `org.updated` | Org settings changed |
| `org.member.invited` | User invited to org |
| `org.member.removed` | User removed from org |
| `org.entity.created` | Legal entity created |
| `org.entity.updated` | Legal entity updated |

### RBAC & Permissions

| Action Type | Trigger |
|---|---|
| `rbac.role.assigned` | Role assigned to user |
| `rbac.role.revoked` | Role revoked from user |
| `rbac.permission.granted` | Granular permission granted |
| `rbac.permission.revoked` | Granular permission revoked |

### Accounting (Ledger)

| Action Type | Trigger |
|---|---|
| `ledger.account.created` | Chart of accounts entry created |
| `ledger.account.updated` | Account details updated |
| `ledger.journal_entry.created` | Journal entry created |
| `ledger.journal_entry.posted` | Journal entry posted |
| `ledger.journal_entry.voided` | Journal entry voided |

### Invoicing

| Action Type | Trigger |
|---|---|
| `invoice.created` | Invoice created |
| `invoice.sent` | Invoice sent to client |
| `invoice.paid` | Invoice marked paid |
| `invoice.voided` | Invoice voided |

### Payroll

| Action Type | Trigger |
|---|---|
| `payroll.run.created` | Payroll run initiated |
| `payroll.run.approved` | Payroll run approved |
| `payroll.run.processed` | Payroll processed/paid |

### Inventory

| Action Type | Trigger |
|---|---|
| `inventory.item.created` | Inventory item created |
| `inventory.item.updated` | Inventory item updated |
| `inventory.stock.adjusted` | Stock level adjusted |

### Bank Reconciliation

| Action Type | Trigger |
|---|---|
| `reconciliation.connection.created` | Bank connected |
| `reconciliation.transaction.matched` | Transaction matched to journal |
| `reconciliation.transaction.unmatched` | Transaction match reversed |

### Tax Filing

| Action Type | Trigger |
|---|---|
| `tax.filing.created` | Tax filing draft created |
| `tax.filing.submitted` | Tax filing submitted |
| `tax.filing.approved` | Filing approved internally |

### AI Copilot

| Action Type | Trigger |
|---|---|
| `ai.copilot.query` | AI query submitted |
| `ai.pipeline.run` | AI pipeline executed |
| `ai.suggestion.accepted` | Suggestion accepted by user |

### Chat

| Action Type | Trigger |
|---|---|
| `chat.channel.created` | Channel created |
| `chat.channel.archived` | Channel archived |
| `chat.channel.member_joined` | User joined channel |
| `chat.channel.member_left` | User left/removed from channel |
| `chat.message.created` | Message sent |
| `chat.message.edited` | Message edited |
| `chat.message.deleted` | Message soft-deleted |
| `chat.attachment.uploaded` | File attachment uploaded |
| `chat.export.created` | eDiscovery chat export started |

### Subscription & Billing

| Action Type | Trigger |
|---|---|
| `billing.subscription.created` | Org subscribed to a plan |
| `billing.subscription.changed` | Plan upgraded/downgraded |
| `billing.credits.topup` | Credits manually added |
| `billing.credits.renewal` | Monthly credits renewed |
| `billing.feature.blocked` | Feature call blocked (insufficient credits) |

### Audit & Exports

| Action Type | Trigger |
|---|---|
| `audit.export.created` | Audit log export requested |
| `audit.export.downloaded` | Exported file downloaded |

---

## 5. AuditService API

```python
# application/services/audit_service.py

class AuditService:
    def __init__(self, db: DatabasePort): ...

    async def record(
        self,
        actor: ActorMetadata | None,
        action_type: str,
        resource_type: str,
        resource_id: str,
        payload: dict,
        credit_cost: Decimal = Decimal("0"),
        source_ip: str = "",
        user_agent: str = "",
    ) -> None:
        """
        Record an immutable audit event. This method must be called from every
        service method that mutates state. It never raises — failures are logged
        to stderr but do not block the calling operation.
        """
```

### Calling Convention

Every service method that mutates state must call `audit_service.record()` **after** the mutation succeeds (not before, to avoid phantom audit events on failure):

```python
async def post_journal_entry(self, actor: ActorMetadata, entry_id: str, ...) -> JournalEntry:
    entry = await self._do_post(entry_id)
    await self.audit_service.record(
        actor=actor,
        action_type="ledger.journal_entry.posted",
        resource_type="journal_entry",
        resource_id=entry_id,
        payload={"entity_id": entry.entity_id, "total_debit": str(entry.total_debit)},
    )
    return entry
```

### System Events (No Actor)

For events triggered by background tasks (Celery), pass `actor=None`. The `actor_id` and `actor_email` will be stored as `null` and `"system"` respectively.

### Error Handling

`AuditService.record()` wraps its DB insert in a try/except. If the insert fails (e.g., DB briefly unavailable), the error is logged at `ERROR` level but the exception is **swallowed** — the calling service must not fail because of an audit write error. This is a deliberate trade-off; the alternative (failing the operation) would be worse for availability.

---

## 6. eDiscovery Export

Org admins can request a time-bounded export of all audit events for their organisation.

### REST API

```
POST /api/v1/admin/audit/export
Authorization: Bearer <org:admin token>

{
  "org_id": "uuid",
  "from_dt": "2026-01-01T00:00:00Z",
  "to_dt": "2026-04-01T00:00:00Z",
  "format": "ndjson"    # or "csv"
}
```

Returns:
```json
{
  "job_id": "uuid",
  "status": "queued",
  "estimated_rows": 15423
}
```

```
GET /api/v1/admin/audit/export/{job_id}
```
Returns status (`queued`, `processing`, `completed`, `failed`) and, on completion, a signed download URL valid for 1 hour.

### Export Format (NDJSON)

Each line is a JSON object matching the audit event schema:
```json
{"id":"...","org_id":"...","actor_id":"...","action_type":"ledger.journal_entry.posted","resource_type":"journal_entry","resource_id":"...","payload_json":{},"payload_hash":"...","credit_cost":"0.00","source_ip":"...","occurred_at":"2026-03-15T10:23:45Z"}
```

### Export Format (CSV)

Headers: `id,org_id,actor_id,actor_email,action_type,resource_type,resource_id,payload_hash,credit_cost,source_ip,occurred_at`

Note: `payload_json` is excluded from CSV format for readability; use NDJSON for full payload.

### Security

- Only `org:admin` role can request exports for their own org.
- `system:admin` can request exports for any org.
- Every export request is itself recorded in the audit log with `action_type = "audit.export.created"`.
- Every download is recorded with `action_type = "audit.export.downloaded"`.

---

## 7. Retention Policy

### Default Retention

- Minimum: **7 years** from event creation.
- Default: 7 years.
- Configurable per org via `org_retention_policies` table (maximum only; can extend, never shorten below 7 years without `system:admin` override).

### Retention Enforcement

A Celery beat task (`tasks/retention_policy.py`) runs **weekly**:

1. Queries events older than the org's retention window.
2. For events past the window, sets `review_flagged = true` on the row.
3. Does **not** delete them — flags them for manual review.

Only a `system:admin` superuser can hard-delete flagged rows via:
```
DELETE /api/v1/admin/audit/purge
{ "org_id": "uuid", "before_dt": "2019-01-01T00:00:00Z" }
```
This action is itself logged in the audit log (yes, even purge operations are logged).

### Org Retention Configuration

```sql
CREATE TABLE org_retention_policies (
  org_id              UUID PRIMARY KEY REFERENCES organisations(id),
  min_retention_years INT NOT NULL DEFAULT 7,
  updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_by          UUID REFERENCES users(id)
);
```

---

## 8. GraphQL API

```graphql
type AuditLogEntry implements Node {
  id: ID!
  org: Organisation!
  actor: User
  actionType: String!
  resourceType: String!
  resourceId: String!
  payloadHash: String!
  creditCost: Float!
  sourceIp: String!
  occurredAt: DateTime!
}

type AuditLogFilter {
  actionTypes: [String!]
  resourceTypes: [String!]
  actorId: ID
  fromDt: DateTime
  toDt: DateTime
}

type Query {
  auditLog(
    orgId: ID!
    filter: AuditLogFilter
    first: Int
    after: String
  ): AuditLogEntryConnection!
}

type Mutation {
  exportAuditLog(
    orgId: ID!
    fromDt: DateTime!
    toDt: DateTime!
    format: ExportFormat!
  ): AuditExportJob!
}

type AuditExportJob implements Node {
  id: ID!
  status: ExportStatus!
  downloadUrl: String      # Populated on completion
  estimatedRows: Int!
  createdAt: DateTime!
  completedAt: DateTime
}

enum ExportFormat { NDJSON CSV }
enum ExportStatus { QUEUED PROCESSING COMPLETED FAILED }
```

---

## 9. Database Schema

```sql
CREATE TABLE immutable_audit_log (
  id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id        UUID NOT NULL REFERENCES organisations(id),
  actor_id      UUID,                           -- nullable for system events
  actor_email   VARCHAR(255) NOT NULL DEFAULT 'system',
  action_type   VARCHAR(100) NOT NULL,
  resource_type VARCHAR(100) NOT NULL,
  resource_id   VARCHAR(255) NOT NULL,
  payload_json  JSONB NOT NULL DEFAULT '{}',
  payload_hash  VARCHAR(64) NOT NULL,           -- SHA-256 hex
  credit_cost   NUMERIC(18,4) NOT NULL DEFAULT 0,
  source_ip     VARCHAR(64) NOT NULL DEFAULT '',
  user_agent    TEXT NOT NULL DEFAULT '',
  review_flagged BOOLEAN NOT NULL DEFAULT FALSE, -- set by retention task
  occurred_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Indexes for common query patterns
CREATE INDEX idx_audit_org_occurred ON immutable_audit_log (org_id, occurred_at DESC);
CREATE INDEX idx_audit_actor ON immutable_audit_log (actor_id, occurred_at DESC);
CREATE INDEX idx_audit_action_type ON immutable_audit_log (action_type, occurred_at DESC);
CREATE INDEX idx_audit_resource ON immutable_audit_log (resource_type, resource_id);

-- Immutability enforcement
CREATE OR REPLACE RULE no_update_audit AS
  ON UPDATE TO immutable_audit_log DO INSTEAD NOTHING;
CREATE OR REPLACE RULE no_delete_audit AS
  ON DELETE TO immutable_audit_log DO INSTEAD NOTHING;

-- Org retention configuration
CREATE TABLE org_retention_policies (
  org_id              UUID PRIMARY KEY REFERENCES organisations(id),
  min_retention_years INT NOT NULL DEFAULT 7,
  updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_by          UUID REFERENCES users(id)
);

-- Export jobs
CREATE TABLE audit_export_jobs (
  id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id          UUID NOT NULL REFERENCES organisations(id),
  requested_by    UUID NOT NULL REFERENCES users(id),
  from_dt         TIMESTAMPTZ NOT NULL,
  to_dt           TIMESTAMPTZ NOT NULL,
  format          VARCHAR(10) NOT NULL DEFAULT 'ndjson',
  status          VARCHAR(20) NOT NULL DEFAULT 'queued',
  row_count       INT,
  storage_path    TEXT,
  download_url    TEXT,
  created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
  completed_at    TIMESTAMPTZ
);
```

---

## 10. Service Architecture

```
application/services/audit_service.py   # AuditService with record() method
application/services/retention_service.py  # Retention policy enforcement
api/v1/audit.py                         # REST: GET /api/v1/admin/audit/*, POST export
api/graphql/types/audit.py              # GraphQL types and resolvers
workers/tasks/retention_policy.py       # Celery beat task
workers/tasks/audit_export.py           # Celery task: generate export files
```

---

## 11. Integration Checklist

Before submitting any PR that adds a new service method with state mutations, verify:

- [ ] `AuditService.record()` is called after each successful mutation.
- [ ] A new `action_type` is added to the registry in this document.
- [ ] The `payload` includes relevant resource identifiers and state changes.
- [ ] Tests verify the audit event is written (assert on `AuditService.record.call_count`).
- [ ] The new action type is handled in the eDiscovery export format (no special handling needed, but document it here).
