# LedgerMind — Testing Guidelines

> **Living document.** Update when test tooling, coverage requirements, or patterns change.
> **Non-negotiable: no blank test files.** Every source file shipped must have at least a smoke test.

---

## Table of Contents

1. [Principles](#1-principles)
2. [Backend Testing (Python / pytest)](#2-backend-testing-python--pytest)
3. [Frontend Testing (Web / Vitest)](#3-frontend-testing-web--vitest)
4. [Mobile Testing (Expo / Jest)](#4-mobile-testing-expo--jest)
5. [E2E Testing](#5-e2e-testing)
6. [Coverage Gates](#6-coverage-gates)
7. [CI Pipeline](#7-ci-pipeline)
8. [Test Data & Fixtures](#8-test-data--fixtures)
9. [Relay Mock Environment Pattern](#9-relay-mock-environment-pattern)
10. [Audit Log Test Pattern](#10-audit-log-test-pattern)
11. [Credit System Test Pattern](#11-credit-system-test-pattern)
12. [Test File Naming & Location](#12-test-file-naming--location)

---

## 1. Principles

- **No blank test files.** Every file committed with `test_` prefix or `.test.ts(x)` suffix must contain at least one meaningful test.
- **No stub assertions.** `assert True` or `expect(true).toBe(true)` are not acceptable.
- **Test behaviour, not implementation.** Test the observable output, not the internal method calls (exception: verifying audit events were emitted).
- **Tests run in isolation.** No test depends on another test's state. Use `setUp`/`tearDown` or pytest fixtures to reset state.
- **Fast by default.** Unit tests must run in < 5s. Integration tests in < 30s per test. Slow tests are marked `@pytest.mark.slow`.
- **Coverage gates are enforced in CI.** PRs that drop coverage below the threshold are blocked.

---

## 2. Backend Testing (Python / pytest)

### Running Tests

```bash
cd backend
PYTHONPATH=src python -m pytest tests -q
```

With coverage:
```bash
PYTHONPATH=src python -m pytest tests -q --cov=src --cov-report=term-missing --cov-fail-under=80
```

Skip live-DB integration tests (which require a real Postgres instance):
```bash
PYTHONPATH=src python -m pytest tests -q -m "not integration"
```

### Test Structure

```
backend/tests/
├── conftest.py               # Shared fixtures (mock ports, actor metadata)
├── unit/
│   ├── test_audit_service.py
│   ├── test_credit_service.py
│   ├── test_chat_service.py
│   ├── test_invoice_service.py
│   └── ...
├── integration/
│   ├── test_auth_router.py
│   ├── test_billing_router.py
│   ├── test_chat_router.py
│   └── ...                   # Marked @pytest.mark.integration
└── graphql/
    ├── test_graphql_chat.py
    ├── test_graphql_billing.py
    └── ...
```

### Service Unit Test Pattern

```python
# tests/unit/test_chat_service.py

import pytest
from unittest.mock import AsyncMock, MagicMock
from application.services.chat_service import ChatService
from application.common import ActorMetadata

@pytest.fixture
def actor():
    return ActorMetadata(
        user_id="user-1",
        org_id="org-1",
        entity_ids=["entity-1"],
        roles=["org:admin"],
        email="admin@example.com",
    )

@pytest.fixture
def mock_db():
    db = AsyncMock()
    db.session.return_value.__aenter__ = AsyncMock(return_value=AsyncMock())
    db.session.return_value.__aexit__ = AsyncMock(return_value=False)
    return db

@pytest.fixture
def mock_audit():
    return AsyncMock()

@pytest.fixture
def chat_service(mock_db, mock_audit):
    return ChatService(db=mock_db, audit_service=mock_audit)

@pytest.mark.asyncio
async def test_create_channel_emits_audit_event(chat_service, mock_audit, actor):
    result = await chat_service.create_channel(
        actor=actor,
        name="engineering",
        display_name="Engineering",
        channel_type="PUBLIC",
    )
    assert result.name == "engineering"
    mock_audit.record.assert_awaited_once()
    call_kwargs = mock_audit.record.call_args.kwargs
    assert call_kwargs["action_type"] == "chat.channel.created"

@pytest.mark.asyncio
async def test_create_channel_requires_org_membership(chat_service, actor):
    actor.org_id = "different-org"
    with pytest.raises(PermissionError):
        await chat_service.create_channel(actor=actor, name="x", ...)
```

### GraphQL Test Pattern

```python
# tests/graphql/test_graphql_chat.py

import pytest
from strawberry.test import GraphQLTestClient
from api.graphql.schema import schema

@pytest.fixture
def client(actor, container):
    return GraphQLTestClient(schema)

@pytest.mark.asyncio
async def test_channels_query_returns_connection(client, actor):
    result = await client.query(
        """
        query {
          channels(orgId: "T3JnOm9yZy0x", first: 10) {
            edges { node { id name } }
            pageInfo { hasNextPage }
          }
        }
        """,
        context_value={"actor": actor, "container": container},
    )
    assert result.errors is None
    assert "edges" in result.data["channels"]
    assert isinstance(result.data["channels"]["edges"], list)
```

### Fixtures (`conftest.py`)

```python
# tests/conftest.py

import pytest
from application.common import ActorMetadata

@pytest.fixture
def actor():
    return ActorMetadata(
        user_id="test-user-1",
        org_id="test-org-1",
        entity_ids=["test-entity-1"],
        roles=["org:admin"],
        email="test@example.com",
    )

@pytest.fixture
def mock_container(mocker):
    container = mocker.MagicMock()
    container.db = mocker.AsyncMock()
    # ... mock other ports
    return container
```

### Marking Integration Tests

```python
import pytest

@pytest.mark.integration  # Skipped without live Postgres
async def test_create_journal_entry_persists_to_db(db_session):
    ...
```

---

## 3. Frontend Testing (Web / Vitest)

### Running Tests

```bash
cd frontend
npm test -- --run           # Run once
npm test                    # Watch mode
npm run test:coverage       # With coverage report
```

### Test Structure

```
frontend/src/
├── components/
│   ├── chat/
│   │   ├── ChannelList.tsx
│   │   └── ChannelList.test.tsx   # Co-located test
│   └── ...
├── pages/
│   ├── ChatPage.tsx
│   └── ChatPage.test.tsx
└── test/
    ├── setup.ts                   # vitest global setup
    └── relay-helpers.ts           # RelayMockEnvironment helpers
```

### Component Test Pattern (with Relay Mock)

```tsx
// frontend/src/components/chat/ChannelList.test.tsx

import { describe, it, expect } from 'vitest';
import { render, screen } from '@testing-library/react';
import { createMockEnvironment, MockPayloadGenerator } from 'relay-test-utils';
import { RelayEnvironmentProvider } from 'react-relay';
import { ChannelList } from './ChannelList';

describe('ChannelList', () => {
  it('renders channel names from Relay data', () => {
    const env = createMockEnvironment();

    render(
      <RelayEnvironmentProvider environment={env}>
        <Suspense fallback={null}>
          <ChannelList orgId="T3JnOm9yZy0x" />
        </Suspense>
      </RelayEnvironmentProvider>
    );

    // Resolve the mock query
    env.mock.resolveMostRecentOperation((operation) =>
      MockPayloadGenerator.generate(operation, {
        ChannelConnection: () => ({
          edges: [
            { node: { id: '1', name: 'general', displayName: 'General', unreadCount: 3 } },
            { node: { id: '2', name: 'engineering', displayName: 'Engineering', unreadCount: 0 } },
          ],
          pageInfo: { hasNextPage: false, endCursor: null },
        }),
      })
    );

    expect(screen.getByText('General')).toBeInTheDocument();
    expect(screen.getByText('Engineering')).toBeInTheDocument();
  });

  it('shows unread badge for channels with unread messages', () => {
    // ... test unread count rendering
  });
});
```

### Mutation Test Pattern

```tsx
it('calls sendMessage mutation on submit', async () => {
  const env = createMockEnvironment();
  render(<MessageComposer channelId="abc" />, { env });

  await userEvent.type(screen.getByRole('textbox'), 'Hello world');
  await userEvent.click(screen.getByRole('button', { name: /send/i }));

  const mutation = env.mock.getMostRecentOperation();
  expect(mutation.request.node.params.name).toBe('SendMessageMutation');
  expect(mutation.request.variables.input.content).toBe('Hello world');
});
```

### Skeleton Smoke Tests

Every Skeleton component has a smoke test that renders without crashing:

```tsx
it('renders without crashing', () => {
  render(<ChannelListSkeleton />);
  // No assertion needed — if render throws, the test fails
});
```

---

## 4. Mobile Testing (Expo / Jest)

### Running Tests

```bash
cd mobile
npx jest --watchAll=false
npx jest --coverage
```

### Test Structure

```
mobile/
├── src/
│   ├── components/
│   │   ├── chat/
│   │   │   ├── MessageRow.tsx
│   │   │   └── MessageRow.test.tsx
│   │   └── skeletons/
│   │       ├── ChannelListSkeleton.tsx
│   │       └── ChannelListSkeleton.test.tsx
│   └── lib/
│       ├── auth/
│       │   └── tokenStore.test.ts
│       └── relay/
│           └── RelayEnvironment.test.ts
└── __tests__/
    └── app/
        ├── login.test.tsx
        └── chat.test.tsx
```

### Pattern

Same as web — use `createMockEnvironment` from `relay-test-utils` and `@testing-library/react-native` for rendering.

```tsx
import { render, screen } from '@testing-library/react-native';
import { createMockEnvironment, MockPayloadGenerator } from 'relay-test-utils';
import { RelayEnvironmentProvider } from 'react-relay';
import { MessageRow } from '../../src/components/chat/MessageRow';

it('renders message content', () => {
  // ...
  expect(screen.getByText('Hello world')).toBeTruthy();
});
```

### Mocking Expo Modules

```javascript
// jest.setup.js
jest.mock('expo-secure-store', () => ({
  getItemAsync: jest.fn().mockResolvedValue('mock-token'),
  setItemAsync: jest.fn().mockResolvedValue(undefined),
  deleteItemAsync: jest.fn().mockResolvedValue(undefined),
}));

jest.mock('expo-notifications', () => ({
  requestPermissionsAsync: jest.fn().mockResolvedValue({ status: 'granted' }),
  getExpoPushTokenAsync: jest.fn().mockResolvedValue({ data: 'ExponentPushToken[xxx]' }),
}));
```

---

## 5. E2E Testing

### Web: Playwright (Phase 6)

```bash
cd frontend
npx playwright test
```

Tests live in `frontend/e2e/`. Each test file covers a full user journey:

```typescript
// frontend/e2e/chat.spec.ts
test('user can send a message in a channel', async ({ page }) => {
  await loginAs(page, 'admin@example.com');
  await page.goto('/chat');
  await page.click('[data-testid="channel-general"]');
  await page.fill('[data-testid="message-input"]', 'Hello E2E');
  await page.click('[data-testid="send-button"]');
  await expect(page.locator('[data-testid="message-content"]').last()).toContainText('Hello E2E');
});
```

### Mobile: Detox (Phase 6)

Detox E2E tests live in `mobile/e2e/`. Configuration in `mobile/.detoxrc.js`.

---

## 6. Coverage Gates

| Project | Minimum Coverage | Enforcement |
|---|---|---|
| `backend/` | 80% lines | `--cov-fail-under=80` in pytest |
| `frontend/` | 80% lines | `coverage.thresholds` in `vite.config.ts` |
| `mobile/` | 80% lines | `coverageThreshold` in `jest.config.js` |

Coverage is measured on **new code only** via diff coverage tools in CI (Phase 6). Existing files below 80% are grandfathered until touched.

Files explicitly excluded from coverage:

- `**/migrations/**`
- `**/__generated__/**` (Relay generated)
- `**/node_modules/**`
- `**/conftest.py`
- `**/test_*.py` (test files themselves)
- Config files (`vite.config.ts`, `relay.config.js`, etc.)

---

## 7. CI Pipeline

```yaml
# .github/workflows/ci.yml (reference)

jobs:
  backend:
    steps:
      - run: cd backend && uv pip install -e ".[dev]"
      - run: cd backend && PYTHONPATH=src python -m pytest tests -q -m "not integration" --cov=src --cov-fail-under=80

  frontend:
    steps:
      - run: cd frontend && npm ci
      - run: cd frontend && npx relay-compiler  # Fail if generated files out of date
      - run: cd frontend && npm run build
      - run: cd frontend && npm test -- --run --coverage

  mobile:
    steps:
      - run: cd mobile && npm ci
      - run: cd mobile && npx relay-compiler
      - run: cd mobile && npx jest --watchAll=false --coverage
```

---

## 8. Test Data & Fixtures

### Backend Fixtures

Common fixtures are in `backend/tests/conftest.py`. Prefer factory functions over global fixtures to avoid state leakage:

```python
def make_actor(**overrides) -> ActorMetadata:
    return ActorMetadata(
        user_id=overrides.get("user_id", "user-1"),
        org_id=overrides.get("org_id", "org-1"),
        entity_ids=overrides.get("entity_ids", ["entity-1"]),
        roles=overrides.get("roles", ["org:admin"]),
        email=overrides.get("email", "test@example.com"),
    )
```

### Frontend / Mobile Mock Data

Use Relay's `MockPayloadGenerator.generate()` — it auto-generates mock data from the GraphQL schema. Override specific fields as needed:

```typescript
MockPayloadGenerator.generate(operation, {
  Message: () => ({
    id: 'message-1',
    content: 'Hello world',
    createdAt: '2026-04-01T10:00:00Z',
  }),
})
```

---

## 9. Relay Mock Environment Pattern

### Setup

Install `relay-test-utils` in both `frontend/` and `mobile/`:

```bash
npm install --save-dev relay-test-utils
```

### Base Test Helper (`test/relay-helpers.ts` in frontend, `__tests__/helpers.ts` in mobile)

```typescript
import { createMockEnvironment } from 'relay-test-utils';
import { RelayEnvironmentProvider } from 'react-relay';
import { render } from '@testing-library/react';

export function renderWithRelay(ui: React.ReactElement) {
  const env = createMockEnvironment();
  const result = render(
    <RelayEnvironmentProvider environment={env}>
      <Suspense fallback={null}>
        {ui}
      </Suspense>
    </RelayEnvironmentProvider>
  );
  return { ...result, env };
}
```

### Resolving Operations in Tests

```typescript
// Resolve the most recent pending operation
env.mock.resolveMostRecentOperation(operation =>
  MockPayloadGenerator.generate(operation)
);

// Reject (simulate error)
env.mock.rejectMostRecentOperation(new Error('Network error'));

// Resolve all pending
env.mock.resolveAllOperations(operation =>
  MockPayloadGenerator.generate(operation)
);
```

---

## 10. Audit Log Test Pattern

Every service test that involves state mutation must assert that an audit event was emitted:

```python
@pytest.mark.asyncio
async def test_send_message_emits_audit_event(chat_service, mock_audit, actor):
    await chat_service.send_message(
        actor=actor,
        channel_id="channel-1",
        content="Hello",
    )
    mock_audit.record.assert_awaited_once()
    kwargs = mock_audit.record.call_args.kwargs
    assert kwargs["action_type"] == "chat.message.created"
    assert kwargs["resource_type"] == "message"
    assert kwargs["actor"] == actor
```

For testing that the audit log itself is truly immutable (integration test):

```python
@pytest.mark.integration
async def test_audit_log_is_immutable(db_session):
    """Verify that Postgres rules prevent UPDATE/DELETE on audit rows."""
    # Insert a row
    await db_session.execute(
        "INSERT INTO immutable_audit_log (...) VALUES (...)"
    )
    row_id = ...

    # Attempt to UPDATE — should be silently ignored
    await db_session.execute(
        f"UPDATE immutable_audit_log SET action_type = 'tampered' WHERE id = '{row_id}'"
    )
    result = await db_session.execute(
        f"SELECT action_type FROM immutable_audit_log WHERE id = '{row_id}'"
    )
    assert result.scalar() != 'tampered'  # Confirm UPDATE had no effect

    # Attempt to DELETE — should be silently ignored
    await db_session.execute(
        f"DELETE FROM immutable_audit_log WHERE id = '{row_id}'"
    )
    result = await db_session.execute(
        f"SELECT COUNT(*) FROM immutable_audit_log WHERE id = '{row_id}'"
    )
    assert result.scalar() == 1  # Row still exists
```

---

## 11. Credit System Test Pattern

```python
@pytest.mark.asyncio
async def test_check_and_consume_deducts_credits(credit_service, mock_db):
    """Credits are atomically deducted when a feature is used."""
    # Arrange: org has 100 credits, ai_pipeline multiplier = 5.0
    mock_db.credit_balance.return_value = Decimal("100.00")
    mock_db.feature_multiplier.return_value = Decimal("5.0")

    # Act
    cost = await credit_service.check_and_consume("org-1", "ai_pipeline", quantity=1)

    # Assert
    assert cost == Decimal("5.0")
    mock_db.update_balance.assert_awaited_once_with("org-1", Decimal("95.0"))
    mock_db.insert_transaction.assert_awaited_once()

@pytest.mark.asyncio
async def test_check_and_consume_raises_on_insufficient_credits(credit_service, mock_db):
    mock_db.credit_balance.return_value = Decimal("2.0")
    mock_db.feature_multiplier.return_value = Decimal("5.0")

    with pytest.raises(InsufficientCreditsError):
        await credit_service.check_and_consume("org-1", "ai_pipeline", quantity=1)

@pytest.mark.asyncio
async def test_feature_not_in_allowed_list_is_blocked(credit_service, mock_db):
    mock_db.allowed_features.return_value = ["copilot_chat"]  # chat not allowed

    with pytest.raises(FeatureNotAllowedError):
        await credit_service.check_and_consume("org-1", "chat", quantity=1)
```

---

## 12. Test File Naming & Location

| Code File | Test File |
|---|---|
| `backend/src/application/services/chat_service.py` | `backend/tests/unit/test_chat_service.py` |
| `backend/src/api/v1/chat.py` | `backend/tests/integration/test_chat_router.py` |
| `backend/src/api/graphql/types/chat.py` | `backend/tests/graphql/test_graphql_chat.py` |
| `frontend/src/components/chat/ChannelList.tsx` | `frontend/src/components/chat/ChannelList.test.tsx` |
| `frontend/src/pages/ChatPage.tsx` | `frontend/src/pages/ChatPage.test.tsx` |
| `mobile/src/components/chat/MessageRow.tsx` | `mobile/src/components/chat/MessageRow.test.tsx` |
| `mobile/app/(app)/chat/index.tsx` | `mobile/__tests__/app/chat.test.tsx` |

### Naming Rules

- Backend: `test_<module_name>.py` prefix.
- Frontend/mobile: `<ComponentName>.test.tsx` (co-located) or `<screen>.test.tsx` (in `__tests__/`).
- E2E: `<feature>.spec.ts` in `e2e/` directory.
