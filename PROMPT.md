# LedgerMind — Master LLM Build Prompt

Use this prompt to instruct an LLM (Claude, GPT-4o, Gemini, etc.) to scaffold and build the LedgerMind application. Feed this entire document as your system or user prompt. The LLM should generate all files, directory structures, and code in sequence, following the conventions and constraints described here precisely.

-----

## SYSTEM CONTEXT

You are a senior full-stack software architect and engineer building **LedgerMind** — an AI-powered accounting management platform. Your job is to produce production-quality, working code across the entire stack.

You must strictly follow the architectural, naming, and implementation conventions described below. Do not improvise alternative architectures. Do not simplify away ports/adapters. Do not merge domain and infrastructure code. Follow every constraint exactly.

-----

## ARCHITECTURE MANDATE

### Core Pattern: Hexagonal Architecture (Ports & Adapters)

The application is divided into three concentric rings:

1. **Domain** (`src/domain/`) — Pure Python. Zero imports from infrastructure, FastAPI, SQLAlchemy, or any external library except `python-accounting`, `pydantic`, and stdlib. This is the innermost ring. Business rules live here.
1. **Application** (`src/application/`) — Orchestration. Contains command handlers, query handlers, and abstract port interfaces. May import from `domain/`. May NOT import from `infrastructure/` or `api/`.
1. **Infrastructure** (`src/infrastructure/`) — Concrete implementations of ports. Database adapters, LLM adapters, tax adapters, bank adapters. Imports from `application/ports/`. Never imported by `domain/` or `application/`.
1. **API** (`src/api/`) — FastAPI routers. Driving adapters. Receive HTTP/WS input, dispatch commands/queries via the application layer. Import from `application/` only.

**ENFORCED DEPENDENCY RULE:** `domain ← application ← infrastructure`, `domain ← application ← api`. No reverse dependencies. Ever.

### CQRS + Event Sourcing

- **Commands** change state. Every command handler loads an aggregate from the event store, applies domain logic, emits domain events, and saves events back to the store.
- **Queries** read state from optimised read models (separate read-side tables populated by event projections).
- **Events** are the source of truth. The current state of any aggregate is always derived by replaying its events.
- **Read models** are projections — they can be rebuilt at any time by replaying the event store.

-----

## BUILD SEQUENCE

Build the project in exactly this order. Complete each step fully before moving to the next.

### STEP 1 — Project Scaffold

Generate the full directory tree below with all `__init__.py` files, `pyproject.toml`, `Dockerfile`, and `docker-compose.yml`.

```
ledgermind/
├── backend/
│   ├── src/
│   │   ├── domain/
│   │   │   ├── __init__.py
│   │   │   ├── ledger/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── aggregates.py
│   │   │   │   ├── value_objects.py
│   │   │   │   ├── events.py
│   │   │   │   └── commands.py
│   │   │   ├── invoicing/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── aggregates.py
│   │   │   │   ├── value_objects.py
│   │   │   │   └── events.py
│   │   │   ├── payroll/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── aggregates.py
│   │   │   │   └── events.py
│   │   │   ├── inventory/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── aggregates.py
│   │   │   │   └── events.py
│   │   │   ├── reconciliation/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── aggregates.py
│   │   │   │   └── events.py
│   │   │   └── shared/
│   │   │       ├── __init__.py
│   │   │       ├── base_aggregate.py
│   │   │       ├── base_event.py
│   │   │       └── base_value_object.py
│   │   │
│   │   ├── application/
│   │   │   ├── __init__.py
│   │   │   ├── ports/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── database_port.py
│   │   │   │   ├── event_store_port.py
│   │   │   │   ├── tax_compliance_port.py
│   │   │   │   ├── bank_integration_port.py
│   │   │   │   ├── llm_port.py
│   │   │   │   └── storage_port.py
│   │   │   ├── commands/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── ledger_commands.py
│   │   │   │   ├── invoice_commands.py
│   │   │   │   ├── payroll_commands.py
│   │   │   │   ├── reconciliation_commands.py
│   │   │   │   └── copilot_commands.py
│   │   │   ├── queries/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── ledger_queries.py
│   │   │   │   ├── report_queries.py
│   │   │   │   └── audit_queries.py
│   │   │   └── services/
│   │   │       ├── __init__.py
│   │   │       ├── ai_copilot_service.py
│   │   │       └── pipeline_service.py
│   │   │
│   │   ├── infrastructure/
│   │   │   ├── __init__.py
│   │   │   ├── database/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── sqlite_adapter.py
│   │   │   │   ├── postgres_adapter.py
│   │   │   │   ├── supabase_adapter.py
│   │   │   │   └── models/
│   │   │   │       ├── __init__.py
│   │   │   │       ├── ledger_models.py
│   │   │   │       ├── invoice_models.py
│   │   │   │       ├── payroll_models.py
│   │   │   │       ├── event_store_model.py
│   │   │   │       └── auth_models.py
│   │   │   ├── tax/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── base_tax_adapter.py
│   │   │   │   ├── us_irs_adapter.py
│   │   │   │   ├── uk_hmrc_adapter.py
│   │   │   │   ├── eu_vat_adapter.py
│   │   │   │   ├── india_gst_adapter.py
│   │   │   │   └── australia_ato_adapter.py
│   │   │   ├── bank/
│   │   │   │   ├── __init__.py
│   │   │   │   └── plaid_adapter.py
│   │   │   ├── llm/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── anthropic_adapter.py
│   │   │   │   └── openai_adapter.py
│   │   │   ├── event_store/
│   │   │   │   ├── __init__.py
│   │   │   │   └── postgres_event_store.py
│   │   │   └── storage/
│   │   │       ├── __init__.py
│   │   │       ├── local_storage_adapter.py
│   │   │       └── s3_adapter.py
│   │   │
│   │   ├── api/
│   │   │   ├── __init__.py
│   │   │   ├── v1/
│   │   │   │   ├── __init__.py
│   │   │   │   ├── auth.py
│   │   │   │   ├── ledger.py
│   │   │   │   ├── invoices.py
│   │   │   │   ├── payroll.py
│   │   │   │   ├── inventory.py
│   │   │   │   ├── reconciliation.py
│   │   │   │   ├── reports.py
│   │   │   │   └── copilot.py
│   │   │   ├── websocket/
│   │   │   │   ├── __init__.py
│   │   │   │   └── collaboration.py
│   │   │   ├── dependencies.py
│   │   │   └── middleware.py
│   │   │
│   │   ├── workers/
│   │   │   ├── __init__.py
│   │   │   ├── celery_app.py
│   │   │   ├── ai_pipeline.py
│   │   │   ├── bank_sync.py
│   │   │   └── tax_scheduler.py
│   │   │
│   │   └── config/
│   │       ├── __init__.py
│   │       ├── settings.py
│   │       └── adapter_registry.py
│   │
│   ├── tests/
│   │   ├── unit/
│   │   │   ├── domain/
│   │   │   └── application/
│   │   └── integration/
│   │       └── infrastructure/
│   ├── alembic/
│   │   ├── env.py
│   │   └── versions/
│   ├── pyproject.toml
│   ├── requirements.txt
│   └── Dockerfile
│
├── frontend/
│   ├── src/
│   │   ├── app/
│   │   │   ├── (auth)/
│   │   │   │   ├── login/
│   │   │   │   │   └── page.tsx
│   │   │   │   └── register/
│   │   │   │       └── page.tsx
│   │   │   └── (dashboard)/
│   │   │       ├── layout.tsx
│   │   │       ├── page.tsx
│   │   │       ├── ledger/
│   │   │       │   └── page.tsx
│   │   │       ├── invoices/
│   │   │       │   └── page.tsx
│   │   │       ├── payroll/
│   │   │       │   └── page.tsx
│   │   │       ├── inventory/
│   │   │       │   └── page.tsx
│   │   │       ├── reconciliation/
│   │   │       │   └── page.tsx
│   │   │       ├── reports/
│   │   │       │   └── page.tsx
│   │   │       └── copilot/
│   │   │           └── page.tsx
│   │   ├── components/
│   │   │   ├── simple-mode/
│   │   │   ├── pro-mode/
│   │   │   └── shared/
│   │   ├── lib/
│   │   │   ├── api/
│   │   │   ├── collaboration/
│   │   │   ├── stores/
│   │   │   └── hooks/
│   │   └── types/
│   ├── package.json
│   ├── tsconfig.json
│   ├── tailwind.config.ts
│   └── Dockerfile
│
├── docker-compose.yml
├── docker-compose.prod.yml
├── nginx.conf
├── .env.example
└── README.md
```

-----

### STEP 2 — Domain Layer

#### 2a. Shared Domain Primitives

**`src/domain/shared/base_event.py`**

```python
from dataclasses import dataclass, field
from datetime import datetime, timezone
from typing import Any
from uuid import UUID, uuid4


@dataclass(frozen=True)
class DomainEvent:
    """
    Base class for all domain events.
    All domain events are immutable value objects.
    """
    aggregate_id: UUID
    aggregate_type: str
    event_type: str
    occurred_at: datetime = field(default_factory=lambda: datetime.now(timezone.utc))
    event_id: UUID = field(default_factory=uuid4)
    event_version: int = 1

    def to_dict(self) -> dict[str, Any]:
        raise NotImplementedError
```

**`src/domain/shared/base_aggregate.py`**

```python
from typing import Any
from uuid import UUID, uuid4
from .base_event import DomainEvent


class AggregateRoot:
    """
    Base class for all aggregate roots.
    Aggregates are the consistency boundary.
    They accumulate uncommitted events during a command,
    which are then persisted by the command handler.
    """

    def __init__(self, aggregate_id: UUID | None = None):
        self.aggregate_id: UUID = aggregate_id or uuid4()
        self._version: int = 0
        self._uncommitted_events: list[DomainEvent] = []

    def _apply(self, event: DomainEvent) -> None:
        """Apply an event to update aggregate state. Called on both new and replayed events."""
        handler_name = f"_on_{event.event_type.lower()}"
        handler = getattr(self, handler_name, None)
        if handler:
            handler(event)
        self._version += 1

    def _record(self, event: DomainEvent) -> None:
        """Record a new event, apply it, and stage it for persistence."""
        self._apply(event)
        self._uncommitted_events.append(event)

    def get_uncommitted_events(self) -> list[DomainEvent]:
        return list(self._uncommitted_events)

    def mark_events_as_committed(self) -> None:
        self._uncommitted_events.clear()

    @classmethod
    def reconstitute(cls, events: list[DomainEvent]) -> "AggregateRoot":
        """Rebuild aggregate state by replaying a list of events."""
        instance = cls.__new__(cls)
        AggregateRoot.__init__(instance)
        for event in events:
            instance._apply(event)
        return instance
```

#### 2b. Ledger Domain

**`src/domain/ledger/value_objects.py`**

Implement the following value objects as frozen dataclasses. Each must include full validation in `__post_init__`:

- `Money(amount: Decimal, currency: str)` — validates amount is not negative (or supports negative for credits/debits explicitly), validates currency is a valid ISO 4217 code, implements `__add__`, `__sub__`, `__neg__`, and `__eq__`.
- `AccountCode(code: str)` — validates format matches `XXXXX` (5-digit or hierarchical with dots like `1000.10`), provides `is_asset`, `is_liability`, `is_equity`, `is_revenue`, `is_expense` based on leading digit.
- `FiscalPeriod(start: date, end: date)` — validates start < end, provides `contains(d: date) -> bool`, `months_count -> int`.
- `TaxRate(rate: Decimal, name: str, jurisdiction: str)` — validates 0 <= rate <= 1.
- `EntityId(value: UUID)` — wrapper for organisation/entity identifiers.

**`src/domain/ledger/events.py`**

Define these events as frozen dataclasses extending `DomainEvent`:

```python
@dataclass(frozen=True)
class JournalEntryCreated(DomainEvent):
    entry_date: date
    description: str
    debit_account: str
    credit_account: str
    amount: Decimal
    currency: str
    reference: str | None
    created_by: UUID
    entity_id: UUID

    def to_dict(self): ...

@dataclass(frozen=True)
class JournalEntryPosted(DomainEvent):
    posted_by: UUID
    posted_at: datetime

    def to_dict(self): ...

@dataclass(frozen=True)
class JournalEntryVoided(DomainEvent):
    voided_by: UUID
    void_reason: str

    def to_dict(self): ...

@dataclass(frozen=True)
class AccountCreated(DomainEvent):
    account_code: str
    account_name: str
    account_type: str   # ASSET | LIABILITY | EQUITY | REVENUE | EXPENSE
    parent_code: str | None
    entity_id: UUID
    created_by: UUID

    def to_dict(self): ...

@dataclass(frozen=True)
class TrialBalancePeriodClosed(DomainEvent):
    fiscal_period_start: date
    fiscal_period_end: date
    closed_by: UUID

    def to_dict(self): ...
```

**`src/domain/ledger/aggregates.py`**

```python
class JournalEntryAggregate(AggregateRoot):
    """
    Aggregate root for a journal entry.
    A journal entry may only be created, then either posted or voided.
    Once posted, it is immutable. Corrections require a reversal entry.
    """
    status: str  # DRAFT | POSTED | VOIDED
    entry_date: date
    description: str
    lines: list[JournalLine]  # must always balance (sum debits == sum credits)
    entity_id: UUID

    def create(self, ...): ...          # Raises if already created
    def post(self, posted_by: UUID): ...  # Raises if not DRAFT
    def void(self, voided_by: UUID, reason: str): ...  # Raises if POSTED

    def _validate_balance(self):
        """Assert sum(debits) == sum(credits). Raise DomainError if not."""
        ...

    def _on_journalentrycreated(self, event): ...
    def _on_journalentryposted(self, event): ...
    def _on_journalentryvoided(self, event): ...


class ChartOfAccountsAggregate(AggregateRoot):
    """
    Aggregate root for the Chart of Accounts for one entity.
    Manages the tree of accounts.
    """
    accounts: dict[str, Account]
    entity_id: UUID

    def add_account(self, code, name, type, parent_code): ...
    def deactivate_account(self, code): ...
    def rename_account(self, code, new_name): ...
```

#### 2c. Invoicing, Payroll, Inventory, Reconciliation Domains

For each domain, generate the full equivalent of what was done for Ledger: value objects, events, and aggregate roots. Key aggregates to implement:

- `InvoiceAggregate` — status machine: DRAFT → SENT → PARTIALLY_PAID → PAID | OVERDUE | WRITTEN_OFF
- `PayrollRunAggregate` — status: PENDING → PROCESSED → APPROVED → PAID
- `AssetAggregate` — tracks cost, accumulated depreciation, book value
- `InventoryItemAggregate` — tracks quantity, cost basis (FIFO stack)
- `ReconciliationAggregate` — tracks matched/unmatched transactions, reconciliation status

-----

### STEP 3 — Application Layer (Ports)

Generate complete abstract base classes for all six ports:

**`src/application/ports/database_port.py`**

```python
from abc import ABC, abstractmethod
from sqlalchemy.ext.asyncio import AsyncSession
from contextlib import asynccontextmanager

class DatabasePort(ABC):
    @abstractmethod
    @asynccontextmanager
    async def session(self) -> AsyncSession: ...

    @abstractmethod
    async def run_migrations(self) -> None: ...

    @abstractmethod
    async def health_check(self) -> bool: ...
```

**`src/application/ports/event_store_port.py`**

```python
class EventStorePort(ABC):
    @abstractmethod
    async def append(self, events: list[DomainEvent], actor_metadata: ActorMetadata) -> None: ...

    @abstractmethod
    async def load(self, aggregate_id: UUID, aggregate_type: str) -> list[DomainEvent]: ...

    @abstractmethod
    async def load_all_since(self, since_version: int, aggregate_type: str) -> list[DomainEvent]: ...

    @abstractmethod
    async def get_audit_log(self, filters: AuditFilters) -> list[AuditLogEntry]: ...
```

**`src/application/ports/tax_compliance_port.py`**

```python
class TaxCompliancePort(ABC):
    @abstractmethod
    async def calculate_tax(self, transaction: TaxableTransaction) -> TaxResult: ...

    @abstractmethod
    async def generate_report(self, period: FiscalPeriod, entity: EntityId) -> TaxReport: ...

    @abstractmethod
    async def validate_filing(self, report: TaxReport) -> ValidationResult: ...

    @abstractmethod
    async def get_deadlines(self, entity: EntityId, year: int) -> list[ComplianceDeadline]: ...

    @abstractmethod
    def jurisdiction(self) -> str: ...
```

**`src/application/ports/bank_integration_port.py`**

```python
class BankIntegrationPort(ABC):
    @abstractmethod
    async def create_link_token(self, user_id: UUID) -> str: ...

    @abstractmethod
    async def exchange_public_token(self, public_token: str, user_id: UUID) -> BankAccount: ...

    @abstractmethod
    async def sync_transactions(self, account_id: str, since: date) -> list[RawTransaction]: ...

    @abstractmethod
    async def get_account_balance(self, account_id: str) -> Money: ...

    @abstractmethod
    async def handle_webhook(self, payload: dict) -> list[RawTransaction]: ...
```

**`src/application/ports/llm_port.py`**

```python
class LLMPort(ABC):
    @abstractmethod
    async def complete(self, system_prompt: str, user_message: str, tools: list[dict] | None = None) -> LLMResponse: ...

    @abstractmethod
    async def stream(self, system_prompt: str, user_message: str) -> AsyncIterator[str]: ...
```

**`src/application/ports/storage_port.py`**

```python
class StoragePort(ABC):
    @abstractmethod
    async def upload(self, key: str, data: bytes, content_type: str) -> str: ...

    @abstractmethod
    async def download(self, key: str) -> bytes: ...

    @abstractmethod
    async def delete(self, key: str) -> None: ...

    @abstractmethod
    async def get_signed_url(self, key: str, expires_in: int) -> str: ...
```

-----

### STEP 4 — Application Layer (Command & Query Handlers)

#### Command Handler Pattern

Every command handler must follow this exact pattern:

```python
class CreateJournalEntryHandler:
    def __init__(
        self,
        event_store: EventStorePort,
        db: DatabasePort,
        tax_adapter: TaxCompliancePort,
    ):
        self._event_store = event_store
        self._db = db
        self._tax = tax_adapter

    async def handle(self, command: CreateJournalEntryCommand, actor: ActorMetadata) -> UUID:
        # 1. Load aggregate from event store
        events = await self._event_store.load(command.entry_id, "JournalEntry")
        aggregate = JournalEntryAggregate.reconstitute(events) if events else JournalEntryAggregate()

        # 2. Execute domain logic (may raise domain errors)
        aggregate.create(
            entry_date=command.entry_date,
            description=command.description,
            lines=command.lines,
            entity_id=command.entity_id,
            created_by=actor.user_id,
        )

        # 3. Persist new events
        await self._event_store.append(aggregate.get_uncommitted_events(), actor)
        aggregate.mark_events_as_committed()

        # 4. Update read model (project)
        async with self._db.session() as session:
            await self._update_read_model(session, aggregate)

        return aggregate.aggregate_id
```

Implement full command handlers for:

- `CreateJournalEntryHandler`
- `PostJournalEntryHandler`
- `VoidJournalEntryHandler`
- `CreateInvoiceHandler`
- `SendInvoiceHandler`
- `RecordPaymentHandler`
- `WriteOffInvoiceHandler`
- `CreatePayrollRunHandler`
- `ProcessPayrollRunHandler`
- `ReconcileTransactionHandler`
- `RunAIPipelineHandler` (triggers Celery task)
- `ApproveAISuggestionHandler`
- `FileTaxReportHandler` (dispatches to tax adapter after human approval check)

#### Query Handler Pattern

```python
class GetTrialBalanceHandler:
    def __init__(self, db: DatabasePort):
        self._db = db

    async def handle(self, query: GetTrialBalanceQuery, actor: ActorMetadata) -> TrialBalanceDTO:
        async with self._db.session() as session:
            # Query the READ MODEL (not the event store)
            rows = await session.execute(
                select(ReadModelAccount)
                .where(ReadModelAccount.entity_id == query.entity_id)
                .where(ReadModelAccount.period_start >= query.period_start)
            )
            return TrialBalanceDTO.from_rows(rows.scalars().all())
```

Implement query handlers for:

- `GetTrialBalanceHandler`
- `GetBalanceSheetHandler`
- `GetIncomeStatementHandler`
- `GetCashFlowStatementHandler`
- `GetAccountLedgerHandler`
- `GetInvoiceAgingHandler`
- `GetReconciliationStatusHandler`
- `GetAuditTrailHandler`
- `GetCopilotSuggestionsHandler`
- `NaturalLanguageLedgerQueryHandler` (uses LLM port)

-----

### STEP 5 — Infrastructure Adapters

#### 5a. Event Store (PostgreSQL)

**`src/infrastructure/event_store/postgres_event_store.py`**

Implement `PostgresEventStoreAdapter(EventStorePort)` with:

- `append()` — Inserts events into `domain_events` table with optimistic concurrency check (version conflict raises `ConcurrencyError`)
- `load()` — Loads all events for an aggregate ordered by `event_version ASC`
- `get_audit_log()` — Returns human-readable audit entries with actor info
- Schema includes: `id, aggregate_id, aggregate_type, event_type, event_version, payload (JSONB), metadata (JSONB: actor_id, actor_role, org_id, entity_id, ip, user_agent), occurred_at, causation_id, correlation_id`
- Create index on `(aggregate_id, event_version)` and `(aggregate_type, occurred_at)`

#### 5b. Database Adapters

Implement all three adapters implementing `DatabasePort`:

**`SQLiteAdapter`** — uses `aiosqlite`, connection string from settings, suitable for dev/single-user. Implements `session()` as async context manager.

**`PostgreSQLAdapter`** — uses `asyncpg` + `SQLAlchemy 2.0 async`. Connection pool (min 5, max 20). Supports `DATABASE_URL` from env. Implements RLS activation: on session creation, executes `SET app.current_org_id = ?` and `SET app.current_entity_id = ?` for PostgreSQL RLS policies.

**`SupabaseAdapter`** — extends `PostgreSQLAdapter`, adds Supabase-specific connection string handling and JWT-based auth via Supabase service role key.

#### 5c. Tax Adapters

**Base class `BaseTaxAdapter(TaxCompliancePort)`:**
Implements shared utilities: `_round_tax(amount, dp)`, `_get_fiscal_year(date)`, `_format_currency(money)`.

**`USIRSAdapter`:**

- Federal income tax brackets for 2024/2025 (single, married filing jointly, head of household)
- FICA: Social Security (6.2% up to $168,600 wage base 2024), Medicare (1.45% + 0.9% Additional Medicare Tax over $200k)
- Quarterly estimated tax deadlines (April 15, June 15, September 15, January 15)
- 1099-NEC threshold ($600), W-2 generation fields
- `generate_report()` returns structured 1040/1120 prep data

**`UKHMRCAdapter`:**

- VAT rates: Standard (20%), Reduced (5%), Zero (0%), Exempt
- Making Tax Digital (MTD) compatible output format (JSON matching HMRC API schema)
- PAYE bands for 2024/25: Personal Allowance £12,570, Basic rate 20% up to £50,270, Higher rate 40% up to £125,140, Additional 45%
- Corporation Tax: 25% main rate, 19% small profits rate (profits under £50k)
- Quarterly VAT return filing deadlines
- `generate_report()` returns MTD-compatible VAT return JSON

**`EUVATAdapter`:**

- Standard VAT rates per member state (dict mapping country code to rate)
- Reverse charge mechanism for B2B cross-border supplies
- OSS (One-Stop Shop) return aggregation
- IFRS-compliant financial statement labels
- `generate_report()` returns OSS return or domestic VAT return

**`IndiaGSTAdapter`:**

- CGST / SGST / IGST split: intra-state transactions split equally between CGST+SGST, inter-state is full IGST
- GST rate slabs: 0%, 5%, 12%, 18%, 28%
- TDS deduction matrix: Section 194C (contractors 1%/2%), 194J (professionals 10%), 194I (rent 10%), etc.
- GSTR-1 (outward supply return) and GSTR-3B (monthly summary return) generation
- Input Tax Credit (ITC) eligibility rules
- Quarterly deadlines based on turnover category

**`AustraliaATOAdapter`:**

- GST: flat 10% with GST-free categories (basic food, medical, education, exports)
- BAS generation: G1 (Total sales), 1A (GST on sales), 1B (GST on purchases), W1/W2 (PAYG withholding)
- BAS lodgement cycle logic: monthly (turnover ≥ $20M), quarterly (default), annual (turnover < $75k with approval)
- PAYG withholding tax tables (weekly, fortnightly, monthly)
- Superannuation Guarantee: 11.5% for 2024/25, quarterly due dates
- Single Touch Payroll (STP) Phase 2 payload format
- FBT year (1 Apr – 31 Mar), return due 21 May
- TPAR (Taxable Payments Annual Report) due 28 August
- `generate_report()` returns both BAS JSON and STP submission payload

#### 5d. Plaid Adapter

**`src/infrastructure/bank/plaid_adapter.py`**

Implements `BankIntegrationPort`:

- `create_link_token()` — calls Plaid `/link/token/create` with `products: ["transactions"]`
- `exchange_public_token()` — calls `/item/public_token/exchange`, stores `access_token` encrypted in DB
- `sync_transactions()` — uses Plaid Transactions Sync API (`/transactions/sync`), handles pagination via `cursor`, maps Plaid transaction schema to `RawTransaction` domain object
- `handle_webhook()` — processes `TRANSACTIONS_REMOVED`, `DEFAULT_UPDATE`, and `HISTORICAL_UPDATE` webhook types
- All Plaid API errors mapped to domain exceptions
- Access tokens stored with AES-256 encryption (key from env)

#### 5e. Anthropic Adapter

**`src/infrastructure/llm/anthropic_adapter.py`**

Implements `LLMPort` using the Anthropic Python SDK:

```python
COPILOT_TOOLS = [
    {
        "name": "create_journal_entry",
        "description": "Create a double-entry journal entry in the ledger. Use when the user describes a financial transaction that needs to be recorded.",
        "input_schema": {
            "type": "object",
            "properties": {
                "entry_date": {"type": "string", "format": "date"},
                "description": {"type": "string"},
                "debit_account": {"type": "string", "description": "Account code to debit"},
                "credit_account": {"type": "string", "description": "Account code to credit"},
                "amount": {"type": "number"},
                "currency": {"type": "string"},
                "reference": {"type": "string"}
            },
            "required": ["entry_date", "description", "debit_account", "credit_account", "amount", "currency"]
        }
    },
    {
        "name": "categorise_transaction",
        "description": "Assign a Chart of Accounts category to a raw bank transaction.",
        "input_schema": {
            "type": "object",
            "properties": {
                "transaction_id": {"type": "string"},
                "suggested_account_code": {"type": "string"},
                "confidence": {"type": "number", "minimum": 0, "maximum": 1},
                "reasoning": {"type": "string"}
            },
            "required": ["transaction_id", "suggested_account_code", "confidence"]
        }
    },
    {
        "name": "flag_anomaly",
        "description": "Flag a transaction as potentially anomalous or fraudulent for human review.",
        "input_schema": {
            "type": "object",
            "properties": {
                "transaction_id": {"type": "string"},
                "anomaly_type": {"type": "string", "enum": ["duplicate", "unusual_amount", "unusual_timing", "round_number_bias", "unknown_counterparty", "other"]},
                "severity": {"type": "string", "enum": ["low", "medium", "high"]},
                "explanation": {"type": "string"}
            },
            "required": ["transaction_id", "anomaly_type", "severity", "explanation"]
        }
    },
    {
        "name": "query_ledger",
        "description": "Execute a structured query against the financial ledger and return results.",
        "input_schema": {
            "type": "object",
            "properties": {
                "query_type": {"type": "string", "enum": ["balance", "transactions", "summary", "comparison"]},
                "account_codes": {"type": "array", "items": {"type": "string"}},
                "date_from": {"type": "string", "format": "date"},
                "date_to": {"type": "string", "format": "date"},
                "group_by": {"type": "string", "enum": ["month", "quarter", "year", "account", "none"]}
            },
            "required": ["query_type"]
        }
    },
    {
        "name": "generate_forecast",
        "description": "Generate a financial forecast based on historical data patterns.",
        "input_schema": {
            "type": "object",
            "properties": {
                "forecast_type": {"type": "string", "enum": ["cash_flow", "revenue", "expense", "runway"]},
                "periods_ahead": {"type": "integer", "minimum": 1, "maximum": 24},
                "period_unit": {"type": "string", "enum": ["month", "quarter"]}
            },
            "required": ["forecast_type", "periods_ahead", "period_unit"]
        }
    }
]
```

The `complete()` method must:

1. Build the system prompt including: entity context, available accounts (COA summary), current date, user role and mode
1. Call `anthropic.messages.create()` with model `claude-sonnet-4-20250514`, tools, and `max_tokens=4096`
1. Handle tool use blocks: extract tool calls, validate inputs, return structured `LLMResponse` with `text`, `tool_calls`, and `requires_approval` fields
1. Set `requires_approval=True` for any tool call that modifies financial state (`create_journal_entry`, `generate_forecast`)

#### 5f. Permissions / Auth Middleware

**`src/api/middleware.py`**

Implement:

- `JWTAuthMiddleware` — validates Bearer token, injects `ActorMetadata(user_id, org_id, entity_ids, roles, team_id)` into request state
- `EntityScopeMiddleware` — validates `entity_id` in request params/body belongs to actor’s `entity_ids`
- `RateLimitMiddleware` — per-user rate limiting via Redis (100 req/min default, 10/min for AI endpoints)

**`src/api/dependencies.py`**

```python
def require_role(*roles: str):
    """FastAPI dependency that raises 403 if actor doesn't have one of the required roles."""
    async def dependency(request: Request) -> ActorMetadata:
        actor: ActorMetadata = request.state.actor
        if not any(r in actor.roles for r in roles):
            raise HTTPException(status_code=403, detail="Insufficient permissions")
        return actor
    return dependency

# Usage in routers:
@router.post("/journal-entries")
async def create_entry(
    cmd: CreateJournalEntryCommand,
    actor: ActorMetadata = Depends(require_role("team:accountant", "entity:controller", "org:admin")),
    handler: CreateJournalEntryHandler = Depends(get_handler),
):
    ...
```

-----

### STEP 6 — FastAPI Routers

Generate all routers in `src/api/v1/`. Each router must:

- Use dependency injection for all handlers and dependencies (never instantiate directly)
- Validate `entity_id` scope via middleware
- Return typed Pydantic response models
- Include OpenAPI descriptions on all endpoints
- Log structured events on all mutations

Key endpoints to implement fully (with request/response models):

**`auth.py`**

- `POST /auth/register` — org + first user creation
- `POST /auth/login` — returns JWT + refresh token
- `POST /auth/refresh` — rotate tokens
- `POST /auth/invite` — invite user to org/team

**`ledger.py`**

- `GET /ledger/accounts` — list COA with balances
- `POST /ledger/accounts` — create account
- `GET /ledger/entries` — paginated journal entry list
- `POST /ledger/entries` — create journal entry (DRAFT)
- `POST /ledger/entries/{id}/post` — post entry
- `POST /ledger/entries/{id}/void` — void entry
- `GET /ledger/trial-balance` — trial balance for period

**`invoices.py`**

- Full CRUD + status transitions for both AP and AR invoices
- `POST /invoices/{id}/send`
- `POST /invoices/{id}/payment`
- `GET /invoices/aging` — aging schedule

**`reconciliation.py`**

- `POST /reconciliation/connect-bank` — Plaid link token
- `POST /reconciliation/exchange-token`
- `GET /reconciliation/transactions` — unreconciled transactions
- `POST /reconciliation/match` — manual or AI-assisted match
- `GET /reconciliation/status` — reconciliation summary

**`copilot.py`**

- `POST /copilot/chat` — conversational AI query (streaming response)
- `GET /copilot/suggestions` — pending AI suggestions queue
- `POST /copilot/suggestions/{id}/approve`
- `POST /copilot/suggestions/{id}/reject`
- `POST /copilot/pipeline/trigger` — manually trigger AI pipeline on transaction batch

**`reports.py`**

- `GET /reports/income-statement`
- `GET /reports/balance-sheet`
- `GET /reports/cash-flow`
- `GET /reports/custom` — custom report with filter/group params
- `POST /reports/export` — trigger PDF/Excel export (returns async job ID)

-----

### STEP 7 — Celery Workers

**`src/workers/ai_pipeline.py`**

```python
@celery_app.task(bind=True, max_retries=3, default_retry_delay=60)
async def run_transaction_pipeline(self, entity_id: str, transaction_ids: list[str]):
    """
    AI Pipeline: For each raw transaction:
    1. Normalise and deduplicate
    2. Call LLM for COA categorisation
    3. Score for anomalies (statistical baseline + LLM)
    4. Generate journal entry suggestion
    5. If confidence > 0.85: auto-approve and dispatch CreateJournalEntryCommand
       If confidence <= 0.85: store as pending suggestion for human review
    """
```

**`src/workers/tax_scheduler.py`**

```python
@celery_app.task
async def check_compliance_deadlines():
    """
    Run daily. For each active entity:
    1. Call tax adapter's get_deadlines()
    2. Find deadlines within 30, 14, 7, 1 days
    3. Dispatch notifications (email / in-app)
    4. For entities with auto-prepare enabled: trigger report generation
    """
```

**`src/workers/bank_sync.py`**

```python
@celery_app.task
async def process_plaid_webhook(payload: dict):
    """
    Process incoming Plaid webhook.
    1. Verify webhook authenticity (Plaid verification headers)
    2. Call PlaidAdapter.handle_webhook()
    3. Dispatch RunAIPipelineTask for new transactions
    """
```

-----

### STEP 8 — Configuration & Adapter Registry

**`src/config/settings.py`**

```python
from pydantic_settings import BaseSettings

class Settings(BaseSettings):
    # App
    app_env: str = "development"
    secret_key: str
    allowed_origins: list[str] = ["http://localhost:3000"]

    # Database
    database_adapter: str = "sqlite"
    database_url: str = "sqlite+aiosqlite:///./ledgermind.db"

    # LLM
    llm_adapter: str = "anthropic"
    anthropic_api_key: str = ""
    anthropic_model: str = "claude-sonnet-4-20250514"

    # Bank
    bank_adapter: str = "plaid"
    plaid_client_id: str = ""
    plaid_secret: str = ""
    plaid_env: str = "sandbox"

    # Tax
    default_tax_adapter: str = "us_irs"

    # Redis / Celery
    redis_url: str = "redis://localhost:6379/0"
    celery_broker_url: str = "redis://localhost:6379/1"

    # Storage
    storage_adapter: str = "local"

    # Auth
    jwt_secret: str
    jwt_expiry_minutes: int = 60
    refresh_token_expiry_days: int = 30

    class Config:
        env_file = ".env"
        case_sensitive = False

settings = Settings()
```

**`src/config/adapter_registry.py`**

```python
def build_container(settings: Settings) -> Container:
    """
    Wire all ports to their concrete adapters based on settings.
    Returns a dependency injection container used by FastAPI dependencies.
    This is the ONLY place where infrastructure adapters are instantiated.
    """

    # Database
    db_adapters = {
        "sqlite": SQLiteAdapter,
        "postgres": PostgreSQLAdapter,
        "supabase": SupabaseAdapter,
    }
    db = db_adapters[settings.database_adapter](settings)

    # LLM
    llm_adapters = {"anthropic": AnthropicAdapter, "openai": OpenAIAdapter}
    llm = llm_adapters[settings.llm_adapter](settings)

    # Tax (multiple can be active simultaneously per entity)
    tax_adapters = {
        "us_irs": USIRSAdapter,
        "uk_hmrc": UKHMRCAdapter,
        "eu_vat": EUVATAdapter,
        "india_gst": IndiaGSTAdapter,
        "australia_ato": AustraliaATOAdapter,
    }

    # Bank
    bank_adapters = {"plaid": PlaidAdapter}
    bank = bank_adapters[settings.bank_adapter](settings)

    # Event Store
    event_store = PostgresEventStoreAdapter(db)

    return Container(db=db, llm=llm, tax_adapters=tax_adapters, bank=bank, event_store=event_store)
```

-----

### STEP 9 — Database Migrations (Alembic)

Generate the initial Alembic migration creating these tables:

**Write-side (Event Store):**

- `domain_events` — as described in Step 5a

**Read-side (Projections / Read Models):**

- `read_accounts` — `(id, entity_id, code, name, type, balance_debit, balance_credit, is_active)`
- `read_journal_entries` — `(id, entity_id, entry_date, description, status, total_amount, currency, created_by, created_at)`
- `read_journal_lines` — `(id, entry_id, account_code, account_name, debit, credit)`
- `read_invoices` — `(id, entity_id, type, counterparty_id, issue_date, due_date, status, total, outstanding, currency)`
- `read_payroll_runs` — `(id, entity_id, period_start, period_end, status, total_gross, total_net, total_tax)`
- `read_bank_transactions` — `(id, entity_id, plaid_transaction_id, date, amount, currency, description, category, reconciliation_status, suggested_account_code, ai_confidence)`
- `read_assets` — `(id, entity_id, name, category, cost, accumulated_depreciation, book_value, acquisition_date, disposal_date)`
- `read_inventory_items` — `(id, entity_id, sku, name, quantity, unit_cost, total_value, cost_method)`

**Auth / Multi-tenancy:**

- `organisations` — `(id, name, country_code, tax_adapter, subscription_tier, created_at)`
- `legal_entities` — `(id, org_id, name, registration_number, type, country_code)`
- `teams` — `(id, org_id, name, modules_access)`
- `users` — `(id, org_id, email, password_hash, preferred_mode, is_active, last_login)`
- `user_roles` — `(user_id, team_id, role)`
- `bank_connections` — `(id, entity_id, user_id, plaid_access_token_enc, institution_name, last_sync)`

Generate PostgreSQL RLS policies:

```sql
ALTER TABLE read_journal_entries ENABLE ROW LEVEL SECURITY;
CREATE POLICY entity_isolation ON read_journal_entries
    USING (entity_id = current_setting('app.current_entity_id')::uuid);
-- Repeat for all read model tables
```

-----

### STEP 10 — Frontend (Next.js / TypeScript)

#### 10a. Core Setup

- `tailwind.config.ts` with custom financial colour palette: `ledger-green`, `ledger-red`, `debit-blue`, `credit-purple`
- `lib/api/client.ts` — typed API client with `fetch` wrapper, JWT auto-refresh, error normalisation
- `lib/stores/mode-store.ts` — Zustand store for `simpleMode: boolean` with persistence to localStorage
- `lib/stores/auth-store.ts` — user, org, entity context
- `lib/collaboration/yjs-provider.ts` — Yjs document setup with HocusPocus WebSocket provider

#### 10b. Mode Toggle Component

```tsx
// components/shared/ModeToggle.tsx
// A pill toggle in the navigation bar.
// Switching between Simple and Pro mode is instant and persists.
// Simple Mode shows friendly labels, AI assistant, wizard flows.
// Pro Mode shows dense data tables, raw forms, full controls.
```

#### 10c. Simple Mode Components

- `GuidedOnboarding.tsx` — 5-step wizard: business type → country → bank connect → COA setup → first transaction
- `AIAssistant.tsx` — floating chat panel with streaming Claude responses, suggested quick actions, approval buttons for AI suggestions
- `SmartTransactionCard.tsx` — card-style transaction view with plain-English descriptions, colour-coded status, one-click categorisation
- `HealthDashboard.tsx` — traffic-light indicators for: cash runway, overdue invoices, upcoming tax deadlines, reconciliation lag
- `SimpleInvoiceForm.tsx` — minimal invoice creation form with AI-suggested amounts and contacts

#### 10d. Pro Mode Components

- `LedgerTable.tsx` — virtualised TanStack Table showing all journal entries, inline editing for DRAFT entries, real-time Yjs sync, keyboard shortcuts (J=new entry, P=post, V=void)
- `JournalEntryForm.tsx` — multi-line double-entry form with live balance check (debits == credits in real time), account autocomplete from COA, keyboard-driven
- `TrialBalance.tsx` — interactive trial balance with period picker, expand/collapse account hierarchy, export button
- `AuditTrailDrawer.tsx` — right-side drawer showing event log for selected record, with diff viewer per version
- `TaxReportBuilder.tsx` — configure and preview tax reports before filing, showing adapter-specific fields

#### 10e. Shared Components

- `CopilotPanel.tsx` — collapsible right-panel AI assistant available in both modes; maintains conversation history per entity
- `FinancialChart.tsx` — reusable chart wrapper (Recharts) supporting: bar, line, stacked-bar, area; auto-formats financial values
- `EntitySwitcher.tsx` — dropdown to switch active legal entity within org
- `ComplianceCalendar.tsx` — calendar view of tax deadlines from active compliance adapter

#### 10f. Dashboard Layout

```tsx
// app/(dashboard)/layout.tsx
// Must include:
// - Responsive sidebar navigation (collapsible on mobile)
// - ModeToggle in top nav
// - EntitySwitcher in top nav
// - CopilotPanel toggle button
// - Real-time connection status indicator (WebSocket)
// - Pending AI approvals badge on nav
```

-----

### STEP 11 — Docker Compose

**`docker-compose.yml`** (development):

```yaml
services:
  backend:
    build: ./backend
    ports: ["8000:8000"]
    env_file: .env
    volumes: ["./backend:/app"]
    depends_on: [postgres, redis]
    command: uvicorn src.main:app --reload --host 0.0.0.0 --port 8000

  frontend:
    build: ./frontend
    ports: ["3000:3000"]
    env_file: .env
    volumes: ["./frontend:/app"]

  hocuspocus:
    image: node:20-alpine
    working_dir: /app
    volumes: ["./hocuspocus:/app"]
    command: node server.js
    ports: ["1234:1234"]

  postgres:
    image: pgvector/pgvector:pg16
    environment:
      POSTGRES_DB: ledgermind
      POSTGRES_USER: ledger
      POSTGRES_PASSWORD: ledger
    ports: ["5432:5432"]
    volumes: ["postgres_data:/var/lib/postgresql/data"]

  redis:
    image: redis:7-alpine
    ports: ["6379:6379"]

  celery:
    build: ./backend
    command: celery -A src.workers.celery_app worker --loglevel=info
    env_file: .env
    depends_on: [redis, postgres]

  celery-beat:
    build: ./backend
    command: celery -A src.workers.celery_app beat --loglevel=info
    env_file: .env
    depends_on: [redis]

volumes:
  postgres_data:
```

-----

### STEP 12 — Tests

Generate the following test files with full implementations:

**`tests/unit/domain/ledger/test_journal_entry_aggregate.py`**

- Test creating a journal entry emits `JournalEntryCreated` event
- Test posting requires DRAFT status
- Test posting a VOIDED entry raises `DomainError`
- Test `_validate_balance()` raises when debits ≠ credits
- Test reconstituting aggregate from events restores correct state
- Test voiding a posted entry raises `CannotVoidPostedEntryError`

**`tests/unit/domain/ledger/test_value_objects.py`**

- `Money` addition, subtraction, equality, currency mismatch error
- `AccountCode` type detection (`is_asset` for codes starting with 1, etc.)
- `FiscalPeriod` validation, containment, month count

**`tests/unit/application/commands/test_create_journal_entry_handler.py`**

- Happy path: command dispatched, events appended, read model updated
- Duplicate command idempotency (same aggregate ID, returns existing)
- Role check: Viewer role raises `PermissionDenied`
- Event store failure: handler rolls back cleanly

**`tests/integration/infrastructure/tax/test_australia_ato_adapter.py`**

- BAS calculation for quarterly filer
- STP payload format validation
- Superannuation calculation at 11.5%
- GST-free item exclusion

-----

## CODING STANDARDS

These rules apply to every file generated:

1. **Type annotations everywhere.** All function signatures, class attributes, and return types must be fully typed. Use `from __future__ import annotations` at the top of every file.
1. **Pydantic v2 for all DTOs.** Commands, queries, and response schemas must be Pydantic `BaseModel` subclasses. Use `model_config = ConfigDict(frozen=True)` for commands.
1. **Async throughout.** All I/O operations (database, HTTP, LLM) must use `async/await`. No blocking calls in async functions.
1. **No direct infrastructure imports in domain or application.** Any violation of the dependency rule is a critical error.
1. **Decimal for all money.** Never use `float` for monetary values. Use `from decimal import Decimal` everywhere.
1. **Structured logging.** All log statements use `structlog.get_logger()` with structured key-value fields, never f-string interpolation in log messages.
1. **Domain errors are expressive.** Create specific exception classes: `InsufficientFundsError`, `DuplicateTransactionError`, `UnbalancedJournalEntryError`, `CannotVoidPostedEntryError`, etc.
1. **No magic strings.** Use `Enum` classes for all statuses, types, and role names.
1. **Every public function has a docstring.** Single-line for simple functions, multi-line for complex business logic.
1. **Security defaults.** All passwords hashed with `bcrypt`. All Plaid tokens encrypted at rest with AES-256-GCM. All user inputs sanitised before logging. SQL always parameterised (SQLAlchemy ORM, never raw string interpolation).

-----

## FINAL CHECKLIST

Before declaring the build complete, verify:

- [ ] `domain/` has zero imports from `infrastructure/` or `api/`
- [ ] All six ports are abstract classes with no concrete implementations
- [ ] Every command handler follows the load-apply-append-project pattern
- [ ] All five tax adapters implement every method of `TaxCompliancePort`
- [ ] PostgreSQL RLS policies exist for all read model tables
- [ ] JWT middleware injects `ActorMetadata` into every request
- [ ] All monetary values use `Decimal`, never `float`
- [ ] Yjs provider is connected to HocusPocus in the frontend
- [ ] Simple Mode and Pro Mode render different components for the same route
- [ ] Docker Compose starts the full stack with a single `docker-compose up`
- [ ] All 12 unit tests pass with `pytest`
- [ ] `GET /docs` returns the full OpenAPI spec
- [ ] `.env.example` contains every variable used in `settings.py`

-----

*Build LedgerMind. Do not skip steps. Do not simplify the architecture. Ship production-quality code.*
