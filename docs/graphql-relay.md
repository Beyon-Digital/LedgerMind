# LedgerMind — GraphQL & Relay Contract

> **Living document.** Update whenever schema types, transport choices, or patterns change.

---

## Table of Contents

1. [Overview](#1-overview)
2. [Relay Server Spec Compliance](#2-relay-server-spec-compliance)
3. [Global Object IDs](#3-global-object-ids)
4. [Connections, Edges & PageInfo](#4-connections-edges--pageinfo)
5. [Subscription Transport](#5-subscription-transport)
6. [Fragment Ownership Model (Frontend)](#6-fragment-ownership-model-frontend)
7. [Suspense Boundary Rules](#7-suspense-boundary-rules)
8. [Mutation Updater Patterns](#8-mutation-updater-patterns)
9. [Persisted Queries Strategy](#9-persisted-queries-strategy)
10. [Error Handling](#10-error-handling)
11. [How to Add a New Type / Field / Mutation](#11-how-to-add-a-new-type--field--mutation)
12. [Backend Schema Organisation](#12-backend-schema-organisation)
13. [Authentication in GraphQL](#13-authentication-in-graphql)

---

## 1. Overview

LedgerMind exposes a **single GraphQL endpoint** at `/api/graphql`. It is built with [Strawberry](https://strawberry.rocks/) (async-native, Pydantic v2 compatible).

- **POST** `/api/graphql` — queries and mutations
- **WebSocket** `/api/graphql` — subscriptions (graphql-ws protocol)

The frontend (web via React/Relay, mobile via Expo/Relay) uses the **Relay** library exclusively for all GraphQL data fetching. The legacy REST API at `/api/v1/*` coexists during the migration period (see [`architecture.md §7`](./architecture.md#7-rest-vs-graphql-coexistence-strategy)).

---

## 2. Relay Server Spec Compliance

All types and queries **must** comply with the [Relay Server Specification](https://relay.dev/docs/guides/graphql-server-specification/).

### Required Features

| Spec Requirement | Implementation |
|---|---|
| `Node` interface with `id: ID!` | Every persistent type implements `Node` |
| `node(id: ID!): Node` root query | Returns any object by its global relay ID |
| Global IDs are opaque base64 strings | `encode_relay_id(type_name, db_id)` utility |
| Cursor-based pagination only | All list fields use Connection types |
| `PageInfo` with `hasNextPage`, `hasPreviousPage`, `startCursor`, `endCursor` | All Connection types include this |
| `edges { node { ... } cursor }` | All Connection types include this |

### Non-Negotiable Rules

- **No offset pagination** — Relay cannot cache offset-based lists correctly.
- **No plain list fields** on types that will be paginated — always use a Connection.
- The `id` field on every `Node` type is the **global Relay ID**, not the raw database UUID.

---

## 3. Global Object IDs

### Encoding

Global IDs are `base64("<TypeName>:<db_uuid>")`, e.g.:

```
Organisation:018f4b2e-1234-7abc-8def-000000000001
→ base64 → "T3JnYW5pc2F0aW9uOjAxOGY0YjJlLTEyMzQtN2FiYy04ZGVmLTAwMDAwMDAwMDAwMQ=="
```

### Backend Utilities (`api/graphql/relay_utils.py`)

```python
def encode_relay_id(type_name: str, db_id: str) -> str:
    return base64.b64encode(f"{type_name}:{db_id}".encode()).decode()

def decode_relay_id(global_id: str) -> tuple[str, str]:
    decoded = base64.b64decode(global_id).decode()
    type_name, db_id = decoded.split(":", 1)
    return type_name, db_id
```

### Rules

- Resolvers always return the **encoded** global ID in the `id` field.
- Mutations that accept an ID argument (e.g., `channelId: ID!`) decode it server-side before DB lookup.
- The raw DB UUID must never be exposed directly in the GraphQL schema.

---

## 4. Connections, Edges & PageInfo

### Generic Types (backend `api/graphql/connection.py`)

```python
@strawberry.type
class PageInfo:
    has_next_page: bool
    has_previous_page: bool
    start_cursor: str | None
    end_cursor: str | None

@strawberry.type
class Edge(Generic[T]):
    node: T
    cursor: str

@strawberry.type
class Connection(Generic[T]):
    edges: list[Edge[T]]
    page_info: PageInfo
    total_count: int
```

These generic types are instantiated per domain type (e.g., `MessageConnection`, `ChannelConnection`).

### Pagination Arguments

All paginated queries accept standard Relay pagination arguments:

```graphql
channels(first: Int, after: String, last: Int, before: String): ChannelConnection!
```

- `first` + `after`: forward pagination (most common).
- `last` + `before`: backward pagination (e.g., loading older chat messages).
- Default page size: **20**. Maximum: **100**.

### Cursor Format

Cursors are opaque base64-encoded strings. Backend uses `base64(str(row_index_or_keyset))`. Clients must treat them as opaque.

---

## 5. Subscription Transport

### Protocol

LedgerMind uses the **`graphql-ws`** protocol over WebSocket (NOT the legacy `subscriptions-transport-ws`).

- Backend: Strawberry's built-in WebSocket handler with `graphql-ws` protocol.
- Web frontend: `graphql-ws` npm package wired into Relay's `Network.create()`.
- Mobile: same `graphql-ws` package via React Native WebSocket.

### Reconnection Rules

| Scenario | Behaviour |
|---|---|
| Network drop | Client attempts reconnect with exponential backoff: 1s, 2s, 4s, 8s, max 30s |
| Auth token expiry during subscription | Client receives `NEXT` error with `extensions.code = "UNAUTHENTICATED"`, refreshes token, reconnects |
| Server restart | All active subscriptions are terminated; clients reconnect automatically |

### Available Subscriptions

```graphql
type Subscription {
  messageAdded(channelId: ID!): Message!
  messageEdited(channelId: ID!): Message!
  messageDeleted(channelId: ID!): MessageDeletedEvent!
  presenceChanged(orgId: ID!): PresenceEvent!
  channelUpdated(orgId: ID!): Channel!
  typingIndicator(channelId: ID!): TypingEvent!
  pipelineCompleted(orgId: ID!): PipelineEvent!
}
```

### Authorization

Every subscription resolver verifies `info.context.actor` on the initial `subscribe` call. Unauthorised subscriptions are rejected before the WebSocket upgrade completes.

---

## 6. Fragment Ownership Model (Frontend)

This is the **core Relay design pattern** used throughout the web and mobile apps.

### Principle

> **Every component owns the data it renders.** A component declares exactly which fields it needs via a co-located GraphQL fragment. The parent never passes data down — it passes the fragment reference.

### Pattern Per Hierarchy Level

| Level | Hook | Purpose |
|---|---|---|
| Page / Route root | `useLazyLoadQuery` | Fetches the root query; must be inside Suspense |
| Container component | `useFragment` | Reads data from a fragment reference |
| Paginated list | `usePaginationFragment` | Cursor pagination with `loadNext` / `loadPrevious` |
| Refetchable data | `useRefetchableFragment` | Re-fetch with new variables (e.g., filters) |
| Real-time | `useSubscription` / `requestSubscription` | Subscribe to live updates |
| Write | `useMutation` | Execute mutations with optional optimistic update |

### Example: Channel List Screen

```tsx
// ChannelsPage.tsx (root — fetches query, owns Suspense boundary)
const query = graphql`
  query ChannelsPageQuery($orgId: ID!) {
    org(id: $orgId) {
      ...ChannelList_org
    }
  }
`;

function ChannelsPage() {
  const data = useLazyLoadQuery<ChannelsPageQuery>(query, { orgId });
  return (
    <Suspense fallback={<ChannelListSkeleton />}>
      <ChannelList org={data.org} />
    </Suspense>
  );
}

// ChannelList.tsx (owns its fragment)
const fragment = graphql`
  fragment ChannelList_org on Organisation
  @argumentDefinitions(
    first: { type: "Int", defaultValue: 20 }
    after: { type: "String" }
  )
  @refetchable(queryName: "ChannelListPaginationQuery") {
    channels(first: $first, after: $after) {
      edges {
        node {
          ...ChannelRow_channel
        }
      }
      pageInfo { hasNextPage endCursor }
    }
  }
`;

function ChannelList({ org }: { org: ChannelList_org$key }) {
  const { data, loadNext, hasNext } = usePaginationFragment(fragment, org);
  // render ...
}

// ChannelRow.tsx (leaf — owns its fragment)
const fragment = graphql`
  fragment ChannelRow_channel on Channel {
    id
    name
    unreadCount
    lastMessage { content createdAt }
  }
`;
```

### Rules

1. Fragment names follow the convention `<ComponentName>_<fieldName>` (e.g., `ChannelRow_channel`).
2. Never spread multiple unrelated fragments into one component — keep fragments focused.
3. Fragments are co-located in the same file as the component (`.graphql` inline or adjacent `.graphql` file in `shared/`).
4. Pages use `useLazyLoadQuery` — never `usePreloadedQuery` unless implementing pre-loading for performance.

---

## 7. Suspense Boundary Rules

### Per-Screen Rule

> **Every route must have exactly one Suspense boundary at the route level**, wrapping the `useLazyLoadQuery` call. Nested Suspense boundaries are allowed for independently loading sub-sections.

### Skeleton Components

Every screen has a dedicated `<ScreenNameSkeleton />` component that:

- Matches the approximate layout of the loaded content.
- Uses the shared `Skeleton` primitive (web: shadcn/ui `Skeleton`; mobile: `expo/ui Skeleton`).
- Never shows a spinner or loading text.

### Example

```tsx
// Route file: pages/chat/ChannelsPage.tsx
export default function ChannelsPage() {
  return (
    <Suspense fallback={<ChannelListSkeleton />}>
      <ChannelsContent />   {/* contains useLazyLoadQuery */}
    </Suspense>
  );
}
```

### Error Boundaries

Wrap each Suspense boundary in an `ErrorBoundary` from `react-error-boundary`:

```tsx
<ErrorBoundary fallback={<ErrorScreen />}>
  <Suspense fallback={<ChannelListSkeleton />}>
    <ChannelsContent />
  </Suspense>
</ErrorBoundary>
```

---

## 8. Mutation Updater Patterns

### Simple Mutation (No Cache Update)

```tsx
const [sendMessage, isSending] = useMutation<SendMessageMutation>(graphql`
  mutation SendMessageMutation($input: SendMessageInput!) {
    sendMessage(input: $input) {
      message { id content createdAt }
    }
  }
`);
```

### Optimistic Update (Chat)

For chat message sends, update the cache optimistically before the server responds:

```tsx
sendMessage({
  variables: { input },
  optimisticUpdater: (store) => {
    const channel = store.get(channelId);
    const newMessage = store.create(`client:newMessage:${Date.now()}`, 'Message');
    newMessage.setValue(input.content, 'content');
    newMessage.setValue(actor.userId, 'authorId');
    // prepend to channel.messages connection
    const connection = ConnectionHandler.getConnection(channel, 'MessageList_messages');
    const edge = ConnectionHandler.createEdge(store, connection, newMessage, 'MessageEdge');
    ConnectionHandler.insertEdgeBefore(connection, edge);
  },
  updater: (store) => {
    // Server response replaces the optimistic record
  },
});
```

### Adding to a Paginated List (after create mutation)

```tsx
updater: (store) => {
  const payload = store.getRootField('createChannel');
  const newChannel = payload.getLinkedRecord('channel');
  const org = store.get(orgId);
  const connection = ConnectionHandler.getConnection(org, 'ChannelList_channels');
  const edge = ConnectionHandler.createEdge(store, connection, newChannel, 'ChannelEdge');
  ConnectionHandler.insertEdgeAfter(connection, edge);
},
```

### Removing from a List (after soft-delete mutation)

```tsx
updater: (store) => {
  const channel = store.get(channelId);
  const org = store.get(orgId);
  const connection = ConnectionHandler.getConnection(org, 'ChannelList_channels');
  ConnectionHandler.deleteNode(connection, channelId);
},
```

---

## 9. Persisted Queries Strategy

| Environment | Strategy |
|---|---|
| Development | Inline queries (no persistence). Relay compiler generates `__generated__/*.graphql.ts` files. |
| CI | `relay-compiler` runs as part of build; fails if generated files are out of date. |
| Production | Manual persisted query manifest (`persisted-queries.json`). Backend validates operation ID before executing. |

The persisted query manifest is generated by:

```bash
relay-compiler --persist-output ./persisted-queries.json
```

Upload the manifest to backend config on deploy. Backend rejects any operation not in the manifest in production mode (`RELAY_PERSISTED_QUERIES=true`).

---

## 10. Error Handling

### GraphQL Error Types

| Type | When | Client Handling |
|---|---|---|
| `AuthenticationError` | JWT missing or expired | Redirect to login / token refresh |
| `AuthorizationError` | Insufficient permissions | Show permission-denied UI |
| `ValidationError` | Invalid input | Show inline field errors |
| `PaymentRequiredError` | Feature not in plan | Show upgrade CTA |
| `NotFoundError` | Resource not found | Show 404 UI |
| `InternalError` | Unexpected server error | Show generic error + retry button |

### Error Extension Shape

All errors include:

```json
{
  "message": "human-readable message",
  "extensions": {
    "code": "UNAUTHENTICATED",
    "field": "email",
    "details": {}
  }
}
```

### Network Error Retry Policy

| Condition | Action |
|---|---|
| HTTP 5xx | Retry up to 3 times with 1s exponential backoff |
| HTTP 401 | Call `refreshToken()`, retry once |
| HTTP 402 | Do not retry; show upgrade UI |
| Network offline | Queue mutation for retry when online (mobile only) |

---

## 11. How to Add a New Type / Field / Mutation

### Step-by-Step (Schema-First)

1. **Update schema** (`api/graphql/types/<module>.py`) — add the Strawberry type/field/mutation.
2. **Implement resolver** — call the existing application service method.
3. **Run Relay compiler**: `npx relay-compiler` in `frontend/` — verify no type errors.
4. **Write fragment** — add the `.graphql` fragment in `frontend/src/` (or `shared/graphql/` for shared).
5. **Write tests** — backend: `tests/test_graphql_<module>.py`; frontend: component test with `RelayMockEnvironment`.
6. **Update docs** — add the new type to the schema reference section below.

### Naming Conventions

| Entity | Convention | Example |
|---|---|---|
| Types | PascalCase | `JournalEntry` |
| Fields | camelCase | `createdAt` |
| Queries | camelCase | `journalEntries` |
| Mutations | camelCase verb | `createJournalEntry` |
| Subscriptions | camelCase past/present | `journalEntryUpdated` |
| Input types | `<Mutation>Input` | `CreateJournalEntryInput` |
| Payload types | `<Mutation>Payload` | `CreateJournalEntryPayload` |
| Fragment names | `<Component>_<field>` | `JournalEntryRow_entry` |

---

## 12. Backend Schema Organisation

```
backend/src/api/graphql/
├── __init__.py
├── schema.py             # Root Query / Mutation / Subscription types
├── context.py            # GraphQLContext dataclass
├── relay_utils.py        # encode/decode global IDs, Connection/Edge/PageInfo generics
├── types/
│   ├── auth.py           # User, Organisation, LegalEntity, Member
│   ├── ledger.py         # Account, JournalEntry, JournalLine
│   ├── invoicing.py      # Invoice, InvoiceLineItem
│   ├── payroll.py        # PayrollRun, PayrollLine
│   ├── inventory.py      # InventoryItem, StockMovement
│   ├── reconciliation.py # BankConnection, BankTransaction
│   ├── reports.py        # FinancialStatement, TrialBalanceRow
│   ├── chat.py           # Channel, Message, MessageAttachment, Presence, ReadState
│   ├── billing.py        # BillingPlan, OrgSubscription, CreditBalance, FeatureUsage
│   ├── copilot.py        # CopilotMessage, CopilotSuggestion
│   ├── tax.py            # TaxFiling, TaxDeadline
│   ├── audit.py          # AuditLogEntry
│   └── rbac.py           # Permission, RolePreset
└── resolvers/
    ├── queries.py
    ├── mutations.py
    └── subscriptions.py
```

---

## 13. Authentication in GraphQL

### HTTP Requests (queries/mutations)

The same `Authorization: Bearer <token>` header used for REST is required for GraphQL. The middleware extracts and validates the token, then injects `ActorMetadata` into `request.state.actor`, which is then placed into `GraphQLContext`.

### WebSocket Subscriptions

The `graphql-ws` protocol sends the auth token in the `ConnectionInit` message payload:

```json
{
  "type": "connection_init",
  "payload": { "Authorization": "Bearer <token>" }
}
```

The backend validates the token when the connection is initialized, before any subscription is accepted.

### Unauthenticated Queries

A small set of queries are allowed without authentication (e.g., `health`, `serverVersion`). These are explicitly whitelisted in the schema context middleware; all others require a valid actor.
