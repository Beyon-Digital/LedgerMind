# LedgerMind — Product & Architecture Guidelines

> **Living document.** Update this file whenever an architectural decision changes.
> Every code phase must begin by reading—and updating if needed—the relevant section here.

---

## Table of Contents

1. [Product Overview](#1-product-overview)
2. [Hexagonal Architecture](#2-hexagonal-architecture)
3. [Repository Layout](#3-repository-layout)
4. [Multi-Tenancy & Data Isolation](#4-multi-tenancy--data-isolation)
5. [Event Sourcing & Immutable Audit Log](#5-event-sourcing--immutable-audit-log)
6. [Feature Flags & Subscription Enforcement](#6-feature-flags--subscription-enforcement)
7. [REST vs GraphQL Coexistence Strategy](#7-rest-vs-graphql-coexistence-strategy)
8. [Authentication & Authorization](#8-authentication--authorization)
9. [Inter-Service Communication](#9-inter-service-communication)
10. [Configuration & Environment Variables](#10-configuration--environment-variables)
11. [Adding a New Domain Module](#11-adding-a-new-domain-module)

---

## 1. Product Overview

LedgerMind is a multi-tenant, multi-entity cloud accounting and business-operations platform targeting SMBs and mid-market organisations. Core pillars:

| Pillar | Description |
|---|---|
| **Core Accounting** | Double-entry ledger, invoicing, payroll, inventory, reconciliation, financial reporting |
| **Tax & Compliance** | Multi-jurisdiction tax filing, document signing, audit-ready audit log |
| **AI Copilot** | DSPy-powered accounting suggestions and pipeline automation |
| **Chat** | Org-wide channels, topics, DMs — paid-tier feature |
| **Subscriptions** | DB-driven credit/token model with per-feature multipliers |
| **Native Mobile** | Expo React Native app with 1:1 feature parity via GraphQL/Relay |

---

## 2. Hexagonal Architecture

LedgerMind follows **Ports & Adapters (Hexagonal)** architecture. The rule is simple:

> **Business logic never imports from infrastructure.** Infrastructure adapters implement port interfaces defined inside `application/ports/`.

```
┌─────────────────────────────────────────────────────────────────┐
│                        DRIVING SIDE                             │
│  HTTP (FastAPI)  │  GraphQL (Strawberry)  │  CLI / Workers      │
└────────────┬────────────────┬─────────────────┬─────────────────┘
             │                │                 │
             ▼                ▼                 ▼
┌─────────────────────────────────────────────────────────────────┐
│                     APPLICATION LAYER                           │
│  Commands / Queries / Services / Feature-Flag Guards            │
│  (pure Python, no I/O imports)                                  │
│                                                                 │
│  Ports (ABCs):                                                  │
│    DatabasePort  StoragePort  LLMPort  SmsPort  EmailPort       │
│    BankIntegrationPort  TaxCompliancePort  AuditAnchorPort ...  │
└────────────┬────────────────────────────────────────────────────┘
             │  (injected at startup via AdapterRegistry)
             ▼
┌─────────────────────────────────────────────────────────────────┐
│                    INFRASTRUCTURE LAYER                         │
│  PostgresAdapter  LocalStorageAdapter  S3Adapter               │
│  AwsSesAdapter  AwsSmsAdapter  StrawberryGraphQLAdapter ...     │
└─────────────────────────────────────────────────────────────────┘
```

### Port Contract Rules

1. Every port is an **abstract base class (ABC)** in `backend/src/application/ports/`.
2. Methods are `async` unless there is a strong reason otherwise.
3. Ports receive and return **domain primitives** (dataclasses, Pydantic models, plain dicts) — never SQLAlchemy models.
4. Infrastructure adapters live in `backend/src/infrastructure/<technology>/`.
5. Adapters are registered once in `backend/src/config/adapter_registry.py` via dependency injection.
6. Tests mock ports, not concrete adapters.

### Adding a New Port

```
backend/src/application/ports/my_new_port.py   ← ABC
backend/src/infrastructure/mytechnology/my_new_adapter.py  ← concrete
backend/src/config/adapter_registry.py         ← register in build_container()
```

---

## 3. Repository Layout

```
LedgerMind/
├── backend/                  # Python FastAPI + Strawberry GraphQL backend
│   ├── alembic/              # DB migrations
│   ├── src/
│   │   ├── api/
│   │   │   ├── v1/           # REST endpoints (kept during Relay migration)
│   │   │   ├── graphql/      # Strawberry schema, resolvers, subscriptions
│   │   │   ├── dependencies.py
│   │   │   └── middleware.py
│   │   ├── application/
│   │   │   ├── ai/           # DSPy modules & signatures
│   │   │   ├── commands/     # Command objects (CQRS)
│   │   │   ├── queries/      # Query objects (CQRS)
│   │   │   ├── ports/        # ABCs — the only public contract
│   │   │   ├── services/     # Application services (orchestrate ports)
│   │   │   ├── common.py     # Shared enums, dataclasses
│   │   │   ├── feature_flags.py  # Legacy tier→flag map (shim during migration)
│   │   │   ├── permissions.py
│   │   │   └── security.py
│   │   ├── config/
│   │   │   └── adapter_registry.py
│   │   ├── domain/           # Domain entities & value objects (no I/O)
│   │   │   ├── ledger/
│   │   │   ├── invoicing/
│   │   │   ├── payroll/
│   │   │   ├── inventory/
│   │   │   ├── reconciliation/
│   │   │   └── shared/
│   │   ├── infrastructure/   # Adapters
│   │   │   ├── audit/
│   │   │   ├── bank/
│   │   │   ├── database/
│   │   │   │   └── models/   # SQLAlchemy ORM models
│   │   │   ├── email/
│   │   │   ├── llm/
│   │   │   ├── sms/
│   │   │   └── storage/
│   │   ├── workers/          # Celery tasks
│   │   └── main.py           # FastAPI app factory
│   └── tests/
├── frontend/                 # React (Vite + Relay) web app — kept as-is
│   └── src/
│       ├── components/
│       ├── lib/
│       │   ├── relay/        # RelayEnvironment, network layer
│       │   └── api/          # Legacy REST hooks (kept during migration)
│       └── pages/
├── mobile/                   # Expo React Native app (Phase 3)
│   └── src/
├── shared/                   # Shared GraphQL operations + locale JSON (Phase 4)
│   ├── graphql/
│   └── locales/
├── hocuspocus/               # Yjs collaboration server
└── docs/                     # ← You are here
```

---

## 4. Multi-Tenancy & Data Isolation

LedgerMind is an **application-level multi-tenant** system using a shared schema. All tenant data is isolated via `org_id` (and optionally `entity_id`) columns.

### Invariants

| Rule | Enforcement |
|---|---|
| Every mutable table has `org_id` | Alembic migration checks in CI |
| Every query filters by `org_id` | `ActorMetadata.org_id` injected into every service call |
| Cross-org reads are impossible | Service methods receive `actor: ActorMetadata` and pass `org_id` to every query |
| Entity-level isolation | `ActorMetadata.entity_ids` is a whitelist; `ensure_entity_access()` is called before any entity-scoped operation |
| Soft-delete only | `deleted_at TIMESTAMPTZ NULL` column; application always appends `WHERE deleted_at IS NULL` |

### Actor Injection Pattern

```python
# api/dependencies.py
async def get_current_actor(request, authorization) -> ActorMetadata:
    ...

# router
@router.get("/invoices")
async def list_invoices(actor: ActorMetadata = Depends(get_current_actor), ...):
    return await invoice_service.list(actor.org_id, ...)
```

### GraphQL Context

In the GraphQL layer, `actor` is injected into the Strawberry `Info.context`:

```python
# api/graphql/context.py
@dataclass
class GraphQLContext:
    actor: ActorMetadata
    container: AdapterContainer
    request: Request
```

All resolvers receive `info: Info[GraphQLContext, None]` and access `info.context.actor`.

---

## 5. Event Sourcing & Immutable Audit Log

Every state-mutating operation **must** emit an audit event. See [`audit-log.md`](./audit-log.md) for the full specification.

### Quick Summary

- Table `immutable_audit_log` — INSERT-only, enforced by Postgres trigger (no UPDATE/DELETE ever).
- Every application service calls `AuditService.record(actor, action_type, resource_type, resource_id, payload, credit_cost)`.
- The audit log is the authoritative event trail for eDiscovery, compliance, and debugging.
- Separate from the existing `event_store` table used for Yjs collaboration.

---

## 6. Feature Flags & Subscription Enforcement

### Current State (Legacy — Shim Only)

`application/feature_flags.py` maps `SubscriptionTier` strings to a `FeatureFlags` dataclass. This is kept as a **read-only shim** during the migration to the new credit-based system.

### New State (DB-Driven Credit System)

See [`subscription-billing.md`](./subscription-billing.md) for the full specification. In summary:

- Plans, allowed features, and per-feature credit multipliers live in `subscription_plans_v2` and `plan_feature_multipliers` DB tables.
- `CreditService.check_and_consume(org_id, feature_key, quantity)` atomically checks balance and deducts credits.
- FastAPI dependency `require_credits(feature_key)` replaces `require_feature(feature_name)`.
- The legacy `get_flags_for_tier()` is shimmed to query the new tables so existing REST routes continue to work without changes.

### Feature Key Registry

Feature keys are lowercase snake-case strings, e.g.:

| Key | Description |
|---|---|
| `copilot_chat` | AI Copilot |
| `ai_pipeline` | AI Pipeline |
| `tax_filing` | Tax Filing |
| `chat` | Chat (channels, DMs) |
| `digital_signing` | Document signing |
| `pro_mode` | Pro/advanced accounting mode |
| `mna_analysis` | M&A due diligence |
| `audit_export` | eDiscovery audit export |

---

## 7. REST vs GraphQL Coexistence Strategy

LedgerMind runs **both REST and GraphQL simultaneously** during the migration period.

| Client | Transport | Status |
|---|---|---|
| Web frontend (legacy hooks) | REST `/api/v1/*` | Stays; no deletion until Relay fully validated |
| Web frontend (new screens) | GraphQL `/api/graphql` via Relay | Additive — feature-flagged per screen |
| Expo native app | GraphQL `/api/graphql` via Relay | New; no REST dependency |
| Third-party integrations | REST `/api/v1/*` | Stays indefinitely |

### Rules

1. **No REST endpoint is deleted** until the feature flag `relay_enabled` is enabled org-wide in production.
2. GraphQL resolvers call the **same application services** as REST handlers — no duplicate business logic.
3. GraphQL is the **canonical contract** for Relay clients. REST is legacy-compatible.
4. Authentication is shared: the same JWT bearer token works for both REST and GraphQL.
5. Mutations available in GraphQL must also be available in REST (dual exposure) until REST sunset.

---

## 8. Authentication & Authorization

### JWT Tokens

- Access token: 30-minute expiry, signed with `JWT_SECRET`.
- Refresh token: 7-day expiry, stored as HttpOnly cookie or in `expo-secure-store` (mobile).
- Payload includes: `sub` (user_id), `org_id`, `entity_ids`, `roles`, `email`, `team_id`.

### RBAC Roles

| Role | Scope |
|---|---|
| `org:admin` | Full org control |
| `entity:controller` | Full access within assigned entities |
| `team:accountant` | Read/write accounting data within team |
| `team:viewer` | Read-only within team |
| `audit:reader` | Read audit logs only |
| `system:admin` | Superuser — used only for admin API endpoints |

### Permission Checks

Use `require_permission(module, action)` dependency for granular RBAC, or `require_role(role)` for coarse checks. Both are in `api/dependencies.py`.

For subscription credit gating, use `require_credits(feature_key)` (defined in Phase 1.5).

---

## 9. Inter-Service Communication

- **Celery + Redis**: background tasks (exports, AI pipeline runs, scheduled reconciliation, retention policy enforcement).
- **WebSocket (Strawberry subscriptions)**: real-time chat events, presence, pipeline status updates.
- **Hocuspocus/Yjs**: collaborative document editing (journal entries, invoices).
- **No microservices**: everything runs in one FastAPI process. Services call each other directly (no HTTP between services).

---

## 10. Configuration & Environment Variables

All configuration is via environment variables. See `.env.example` for the full list. Key variables:

| Variable | Purpose |
|---|---|
| `DATABASE_URL` | PostgreSQL connection string |
| `REDIS_URL` | Redis for Celery + presence TTL |
| `JWT_SECRET` | Token signing key |
| `CHAT_STORAGE_BACKEND` | `local` (dev) or `s3` (prod) |
| `S3_BUCKET_CHAT` | S3 bucket for chat attachments |
| `AWS_REGION` | AWS region for S3/SES/SMS |
| `OPENAI_API_KEY` | LLM provider key |
| `DSPY_ENABLED` | Enable DSPy pipeline |
| `RELAY_ENABLED` | Feature flag: enable Relay GraphQL on web frontend |

---

## 11. Adding a New Domain Module

1. **Domain**: add entities/value objects in `domain/<module>/`.
2. **Port**: add `application/ports/<module>_port.py` ABC.
3. **Service**: add `application/services/<module>_service.py`.
4. **Infrastructure**: add `infrastructure/<technology>/<module>_adapter.py`.
5. **REST**: add `api/v1/<module>.py` router, register in `main.py`.
6. **GraphQL**: add type/resolver/mutation in `api/graphql/types/<module>.py`, register in schema.
7. **DB model**: add `infrastructure/database/models/<module>_models.py`, create Alembic migration.
8. **Tests**: add `tests/test_<module>_service.py` (unit) and `tests/test_<module>_router.py` (integration).
9. **Docs**: update relevant `docs/` file.
10. **Audit**: every mutating service method calls `AuditService.record(...)`.
