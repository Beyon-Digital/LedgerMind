# LedgerMind — Subscription & Billing Specification

> **Living document.** Update when plan structure, credit rules, or admin API changes.

---

## Table of Contents

1. [Overview](#1-overview)
2. [Data Model](#2-data-model)
3. [Credit Calculation](#3-credit-calculation)
4. [Runtime Enforcement](#4-runtime-enforcement)
5. [Admin-Managed Plans](#5-admin-managed-plans)
6. [Legacy Feature Flags Shim](#6-legacy-feature-flags-shim)
7. [Credit Top-Up, Expiry & Rollover](#7-credit-top-up-expiry--rollover)
8. [API Contract](#8-api-contract)
9. [GraphQL Types](#9-graphql-types)
10. [Default Plans & Feature Keys](#10-default-plans--feature-keys)
11. [Database Schema](#11-database-schema)
12. [Service Architecture](#12-service-architecture)

---

## 1. Overview

LedgerMind uses a **database-driven credit/token system** for subscription management. All plan definitions, feature allowances, and per-feature credit multipliers live in the database and are managed by backend administrators at runtime — no code deploy is needed to change pricing or feature access.

### Key Properties

- **No hardcoded pricing** — everything is read from DB at runtime.
- **Allowed-feature list** — a plan explicitly lists which feature keys are accessible; any feature not in the list is blocked regardless of credit balance.
- **Per-feature credit multipliers** — each feature can have a different credit cost per call, configurable per plan.
- **Atomic deduction** — credits are deducted atomically using `SELECT FOR UPDATE` to prevent double-spending.
- **Ledger trail** — every credit deduction is recorded in `credit_transactions` for audit and reporting.

---

## 2. Data Model

### Tables

| Table | Purpose |
|---|---|
| `subscription_plans_v2` | Plan definitions (name, monthly credits, rollover flag, active status) |
| `plan_feature_multipliers` | Per-plan per-feature credit multiplier and enabled status |
| `org_subscriptions` | Links an org to a plan with billing period dates |
| `org_credit_ledger` | Current credit balance per org (mutable, row-locked for atomic updates) |
| `credit_transactions` | Append-only ledger of all credit deductions and top-ups |

---

## 3. Credit Calculation

### Formula

```
usage_cost = quantity × feature_multiplier
```

Where:
- `quantity` is the number of units consumed (usually `1` per API call; can be `N` for bulk operations like AI batch processing).
- `feature_multiplier` is read from `plan_feature_multipliers` for the org's current plan and the requested feature key.

### Example

An org is on a plan with:
- `monthly_credits = 10,000`
- `ai_pipeline` feature with `credit_multiplier = 5.0`
- `chat` feature with `credit_multiplier = 0.1`

Calling the AI pipeline once costs `1 × 5.0 = 5 credits`.
Sending a chat message costs `1 × 0.1 = 0.1 credits`.

### Behaviour When Multiplier Is Not Set

If a feature is in the allowed-feature list but has no entry in `plan_feature_multipliers` (or `is_enabled = false` for its entry), it is treated as **free** (multiplier = 0) — no credits are deducted but access is still granted.

If a feature is **not** in the allowed-feature list, access is **blocked** regardless of credit balance.

---

## 4. Runtime Enforcement

### Dependency: `require_credits(feature_key)`

This is a FastAPI dependency (analogous to the legacy `require_feature()`) that:

1. Reads the org's current plan from `org_subscriptions`.
2. Checks the plan's `allowed_features` list — if the feature is not present, raises `HTTP 402`.
3. Reads the feature's `credit_multiplier` from `plan_feature_multipliers`.
4. Calls `CreditService.check_and_consume(org_id, feature_key, quantity, multiplier)`.
5. If insufficient balance, raises `HTTP 402` with detail `"insufficient_credits"`.
6. On success, the request proceeds and credits are deducted.

### Atomic Deduction in `CreditService`

```python
async def check_and_consume(
    self, org_id: str, feature_key: str, quantity: int = 1
) -> Decimal:
    """
    Atomically check credit balance and deduct usage_cost.
    Returns the cost deducted.
    Raises InsufficientCreditsError if balance < cost.
    Uses SELECT FOR UPDATE on org_credit_ledger to prevent races.
    """
```

Implementation uses a single transaction with `SELECT ... FOR UPDATE` on the `org_credit_ledger` row:

```sql
BEGIN;
SELECT credits_balance FROM org_credit_ledger
WHERE org_id = $1 FOR UPDATE;
-- check balance >= cost
UPDATE org_credit_ledger
SET credits_balance = credits_balance - $cost,
    credits_used_month = credits_used_month + $cost
WHERE org_id = $1;
INSERT INTO credit_transactions (...) VALUES (...);
COMMIT;
```

---

## 5. Admin-Managed Plans

All plan management is done via a superuser-only admin API. No code changes are needed to add/modify plans.

### Admin API Endpoints

All endpoints require `system:admin` role.

```
POST   /api/v1/admin/plans                        # Create plan
GET    /api/v1/admin/plans                        # List plans
GET    /api/v1/admin/plans/{plan_id}              # Get plan
PATCH  /api/v1/admin/plans/{plan_id}              # Update plan (name, credits, active)
DELETE /api/v1/admin/plans/{plan_id}              # Soft-deactivate (is_active=false)

POST   /api/v1/admin/plans/{plan_id}/features     # Add feature to plan's allowed list
DELETE /api/v1/admin/plans/{plan_id}/features/{feature_key}  # Remove feature

POST   /api/v1/admin/plans/{plan_id}/multipliers  # Set/update feature multiplier
GET    /api/v1/admin/plans/{plan_id}/multipliers  # List multipliers

POST   /api/v1/admin/orgs/{org_id}/subscription   # Assign plan to org
PATCH  /api/v1/admin/orgs/{org_id}/subscription   # Change plan / extend period
POST   /api/v1/admin/orgs/{org_id}/credits/topup  # Manual credit top-up
```

### Plan Object

```json
{
  "id": "uuid",
  "name": "Growth",
  "monthly_credits": 10000,
  "rollover_credits": 2000,
  "allowed_features": ["copilot_chat", "ai_pipeline", "chat", "tax_filing"],
  "is_active": true,
  "created_at": "2026-01-01T00:00:00Z",
  "updated_at": "2026-01-01T00:00:00Z"
}
```

### Feature Multiplier Object

```json
{
  "id": "uuid",
  "plan_id": "uuid",
  "feature_key": "ai_pipeline",
  "credit_multiplier": "5.00",
  "is_enabled": true,
  "created_at": "2026-01-01T00:00:00Z"
}
```

---

## 6. Legacy Feature Flags Shim

The existing `application/feature_flags.py` and `require_feature()` dependency are **kept as a read-only shim** during the migration period. The shim works as follows:

```python
# application/feature_flags.py (shimmed)
def get_flags_for_tier(tier: str) -> FeatureFlags:
    """
    SHIM: If new DB-driven plan system is available, query it.
    Falls back to hardcoded tier map for backward compatibility.
    """
```

The `require_feature(name)` dependency is updated to call `require_credits(name)` internally when the new system is initialised. This means existing REST endpoints that use `require_feature()` automatically migrate to the new system without code changes.

### Migration Cutover

When `BILLING_V2_ENABLED=true` is set in environment:
1. `get_flags_for_tier()` queries `subscription_plans_v2` instead of the hardcoded map.
2. `require_feature()` delegates to `require_credits()`.
3. The old `_TIER_FLAGS` dict is no longer used.

---

## 7. Credit Top-Up, Expiry & Rollover

### Monthly Renewal

A Celery beat task runs on the 1st of each month:

1. For each active org subscription, resets `credits_used_month = 0`.
2. Sets `credits_balance = plan.monthly_credits + min(current_rollover_balance, plan.rollover_credits)`.
3. Records a `credit_transactions` row with `action_type = 'monthly_renewal'`.

### Rollover

- Plans can define `rollover_credits` — the maximum number of unused credits that roll over to the next month.
- Rollover is calculated as `min(credits_balance_at_period_end, plan.rollover_credits)`.
- Rolled-over credits do not count toward `monthly_credits` for reporting purposes.

### Manual Top-Up

Admins can add credits at any time via `POST /api/v1/admin/orgs/{org_id}/credits/topup`. These credits are added to `credits_balance` and recorded in `credit_transactions` with `action_type = 'admin_topup'`.

### Credit Expiry

Purchased/top-up credits do not expire unless the org subscription is cancelled. On cancellation:
- Credits balance is frozen (no new deductions).
- Org admin receives a notification with 30-day grace period.
- After grace period, `is_active` on the subscription is set to `false`.

---

## 8. API Contract

### Public Billing Endpoints (org members)

```
GET /api/v1/billing/credits
```
Returns current credit balance and usage for the org.

```json
{
  "org_id": "uuid",
  "plan_name": "Growth",
  "credits_balance": 8543.70,
  "credits_used_month": 1456.30,
  "monthly_credits": 10000,
  "period_start": "2026-04-01",
  "period_end": "2026-04-30"
}
```

```
GET /api/v1/billing/features
```
Returns the list of features available on the org's current plan with their multipliers.

```json
{
  "plan_name": "Growth",
  "features": [
    { "key": "copilot_chat", "multiplier": "1.00", "is_enabled": true },
    { "key": "ai_pipeline", "multiplier": "5.00", "is_enabled": true },
    { "key": "chat", "multiplier": "0.10", "is_enabled": true }
  ]
}
```

```
GET /api/v1/billing/transactions?page=1&per_page=50
```
Returns paginated credit transaction history for the org.

---

## 9. GraphQL Types

```graphql
type BillingPlan implements Node {
  id: ID!
  name: String!
  monthlyCredits: Float!
  rolloverCredits: Float!
  allowedFeatures: [FeatureConfig!]!
  isActive: Boolean!
}

type FeatureConfig {
  key: String!
  creditMultiplier: Float!
  isEnabled: Boolean!
}

type OrgSubscription implements Node {
  id: ID!
  org: Organisation!
  plan: BillingPlan!
  creditsBalance: Float!
  creditsUsedMonth: Float!
  periodStart: Date!
  periodEnd: Date!
}

type CreditTransaction implements Node {
  id: ID!
  featureKey: String!
  creditsConsumed: Float!
  actionType: CreditActionType!
  occurredAt: DateTime!
  balanceAfter: Float!
}

enum CreditActionType {
  FEATURE_USAGE
  MONTHLY_RENEWAL
  ADMIN_TOPUP
  SUBSCRIPTION_CHANGE
}
```

---

## 10. Default Plans & Feature Keys

### Feature Key Registry

| Feature Key | Description | Default Multiplier (Growth) |
|---|---|---|
| `copilot_chat` | AI Copilot chat | 1.0 |
| `ai_pipeline` | AI accounting pipeline | 5.0 |
| `ai_optimization` | AI balance sheet optimization | 10.0 |
| `digital_signing` | Document e-signing | 2.0 |
| `tax_filing` | Tax filing submission | 5.0 |
| `pro_mode` | Advanced accounting mode | 0.0 (free) |
| `mna_analysis` | M&A due diligence | 20.0 |
| `chat` | Org chat (channels + DMs) | 0.1 |
| `audit_export` | eDiscovery audit export | 5.0 |

### Default Plan Structure

| Plan | Monthly Credits | Rollover | Allowed Features |
|---|---|---|---|
| **Starter** | 1,000 | 0 | `copilot_chat`, `pro_mode` |
| **Growth** | 10,000 | 2,000 | `copilot_chat`, `ai_pipeline`, `pro_mode`, `chat`, `digital_signing` |
| **Pro** | 50,000 | 10,000 | All features |
| **Enterprise** | Unlimited (999,999,999) | 0 | All features, custom multipliers |

These defaults are seeded via an Alembic data migration and can be modified by admins.

---

## 11. Database Schema

```sql
-- Subscription plans
CREATE TABLE subscription_plans_v2 (
  id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  name             VARCHAR(100) NOT NULL UNIQUE,
  monthly_credits  NUMERIC(18,4) NOT NULL DEFAULT 0,
  rollover_credits NUMERIC(18,4) NOT NULL DEFAULT 0,
  is_active        BOOLEAN NOT NULL DEFAULT TRUE,
  created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Per-plan per-feature multipliers
CREATE TABLE plan_feature_multipliers (
  id                UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  plan_id           UUID NOT NULL REFERENCES subscription_plans_v2(id),
  feature_key       VARCHAR(100) NOT NULL,
  credit_multiplier NUMERIC(10,4) NOT NULL DEFAULT 1.0,
  is_enabled        BOOLEAN NOT NULL DEFAULT TRUE,
  created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (plan_id, feature_key)
);

-- Org subscriptions (which org is on which plan)
CREATE TABLE org_subscriptions (
  id             UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id         UUID NOT NULL UNIQUE REFERENCES organisations(id),
  plan_id        UUID NOT NULL REFERENCES subscription_plans_v2(id),
  period_start   DATE NOT NULL,
  period_end     DATE NOT NULL,
  is_active      BOOLEAN NOT NULL DEFAULT TRUE,
  created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Credit ledger (mutable balance)
CREATE TABLE org_credit_ledger (
  id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id              UUID NOT NULL UNIQUE REFERENCES organisations(id),
  credits_balance     NUMERIC(18,4) NOT NULL DEFAULT 0,
  credits_used_month  NUMERIC(18,4) NOT NULL DEFAULT 0,
  updated_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Credit transactions (append-only)
CREATE TABLE credit_transactions (
  id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id           UUID NOT NULL REFERENCES organisations(id),
  feature_key      VARCHAR(100),
  credits_consumed NUMERIC(18,4) NOT NULL,
  action_type      VARCHAR(50) NOT NULL,
  resource_id      UUID,
  actor_id         UUID REFERENCES users(id),
  occurred_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
  balance_after    NUMERIC(18,4) NOT NULL
);

-- Prevent UPDATE/DELETE on credit_transactions (append-only enforcement)
CREATE OR REPLACE RULE no_update_credit_transactions AS
  ON UPDATE TO credit_transactions DO INSTEAD NOTHING;
CREATE OR REPLACE RULE no_delete_credit_transactions AS
  ON DELETE TO credit_transactions DO INSTEAD NOTHING;
```

---

## 12. Service Architecture

```
application/services/credit_service.py       # check_and_consume, get_balance, topup
application/services/subscription_service.py # Plan CRUD, org subscription management (updated)
api/v1/billing.py                            # Public billing endpoints (updated)
api/v1/admin/plans.py                        # Admin plan management endpoints
api/v1/admin/subscriptions.py                # Admin org subscription endpoints
api/graphql/types/billing.py                 # GraphQL types and resolvers
```

### Integration Points

- `require_credits(feature_key)` in `api/dependencies.py` — used as a FastAPI dependency on any route that consumes a feature.
- `CreditService` is injected via `AdapterRegistry` into all application services that need to consume credits.
- `AuditService.record()` is called from within `CreditService.check_and_consume()` with `credit_cost` populated.
