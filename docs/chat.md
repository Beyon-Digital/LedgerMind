# LedgerMind — Chat Feature Specification

> **Living document.** Update this file when chat requirements evolve.
> Chat is a **paid-tier feature** gated by the `chat` feature key.

---

## Table of Contents

1. [Feature Overview](#1-feature-overview)
2. [Channel Model](#2-channel-model)
3. [Direct Messages & Group DMs](#3-direct-messages--group-dms)
4. [Message Lifecycle](#4-message-lifecycle)
5. [Topics (Threads)](#5-topics-threads)
6. [Attachments & File Storage](#6-attachments--file-storage)
7. [Presence Model](#7-presence-model)
8. [Read State & Unread Counts](#8-read-state--unread-counts)
9. [Retention, Compliance & eDiscovery](#9-retention-compliance--ediscovery)
10. [RBAC & Feature-Flag Gating](#10-rbac--feature-flag-gating)
11. [Rate Limiting & Anti-Spam](#11-rate-limiting--anti-spam)
12. [GraphQL API Reference](#12-graphql-api-reference)
13. [Database Schema](#13-database-schema)
14. [Backend Service Architecture](#14-backend-service-architecture)
15. [Push Notifications](#15-push-notifications)

---

## 1. Feature Overview

Chat provides real-time communication within a LedgerMind organisation. It supports:

- **Org-wide channels** — public or private, visible/joinable by all org members.
- **Topics (threads)** — threaded conversations within a channel message.
- **Direct messages** — 1:1 private conversations between org members.
- **Group DMs** — private group conversations (up to 20 participants).
- **Attachments** — files and images attached to messages, stored locally in development and in S3 in production.
- **Real-time delivery** — via GraphQL subscriptions over WebSocket.
- **Compliance** — soft-delete only, full eDiscovery export, configurable retention.

Chat is gated by the `chat` feature key in the subscription/credit system. Organisations without a plan that includes `chat` cannot access any chat functionality.

---

## 2. Channel Model

### Channel Types

| Type | Description |
|---|---|
| `PUBLIC` | Visible to all org members. Anyone can join. |
| `PRIVATE` | Visible only to members. Invite-only. |
| `ANNOUNCEMENT` | Read-only for non-admins. Only `chat:manage` can post. |

### Channel Fields

```
Channel {
  id: ID!                   # Global Relay ID
  org: Organisation!
  name: String!             # URL-safe slug, e.g. "general", "accounting-team"
  displayName: String!      # Human-readable name
  description: String
  type: ChannelType!        # PUBLIC | PRIVATE | ANNOUNCEMENT
  topic: String             # Channel topic/purpose line
  isArchived: Boolean!
  createdBy: User!
  createdAt: DateTime!
  archivedAt: DateTime
  members: ChannelMemberConnection!
  messages(first, after, last, before): MessageConnection!
  unreadCount: Int!         # Per-viewer computed field
  lastMessage: Message
}
```

### Channel Name Rules

- Lowercase, alphanumeric, hyphens only (`^[a-z0-9-]{1,80}$`).
- Unique within an org.
- `general` channel is auto-created when an org is provisioned and cannot be archived.

---

## 3. Direct Messages & Group DMs

### DM Conversations

A `DirectConversation` represents a conversation between 2 or more users.

```
DirectConversation {
  id: ID!
  org: Organisation!
  type: ConversationType!   # DM | GROUP_DM
  participants: [User!]!    # 2 for DM, 2-20 for GROUP_DM
  name: String              # Optional name for GROUP_DM
  messages(first, after, last, before): MessageConnection!
  unreadCount: Int!
  lastMessage: Message
  createdAt: DateTime!
}
```

### DM Rules

- A DM between two users in the same org is unique and idempotent — opening a new DM with the same person returns the existing conversation.
- Group DMs can be named by any participant.
- Group DMs support up to **20 participants**.
- Participants can leave a group DM; the conversation remains accessible to remaining participants.
- DMs do not support topics/threads.

---

## 4. Message Lifecycle

### States

```
SENT → (optionally) EDITED → (optionally) DELETED
```

There is no "draft" state — messages are sent immediately.

### Rules

- **No hard delete** — messages are soft-deleted by setting `deleted_at`.
- A deleted message is displayed as _"This message was deleted"_ with no content.
- Attachments on deleted messages remain stored but their URLs are no longer served.
- Edit history is stored: `MessageEdit { messageId, previousContent, editedAt, editedBy }`.
- Messages can only be edited by their author.
- Messages can be soft-deleted by the author OR a user with `chat:manage` permission.
- Every edit and deletion is recorded in the immutable audit log.

### Message Fields

```
Message {
  id: ID!
  channel: Channel          # Null for DMs
  conversation: DirectConversation  # Null for channel messages
  author: User!
  content: String!          # Markdown-safe text
  attachments: [MessageAttachment!]!
  replyTo: Message          # Parent message for topics/threads
  threadCount: Int!         # Number of replies in this thread
  editedAt: DateTime        # Null if never edited
  deletedAt: DateTime       # Null if not deleted; always returned to preserve list positions
  isDeleted: Boolean!
  createdAt: DateTime!
  reactions: [MessageReaction!]!
}
```

---

## 5. Topics (Threads)

A **topic** is a threaded reply chain on a specific message.

- Any message in a channel can be the root of a topic.
- Thread replies are messages with `replyTo` pointing to the root message.
- Thread replies are **not** shown in the main channel timeline — only in the thread pane.
- `threadCount` on the root message shows the number of replies.
- DMs do not support topics.

---

## 6. Attachments & File Storage

### Attachment Lifecycle

1. Client calls `uploadAttachment` mutation → backend returns an `AttachmentUploadToken` with a presigned upload URL.
2. Client uploads the file directly to the storage backend (S3 PUT or local HTTP PUT endpoint).
3. Client confirms the upload by calling `confirmAttachment` mutation.
4. Confirmed attachment is associated with the next `sendMessage` call.

### Storage Adapters

LedgerMind uses the `ChatStoragePort` abstraction (same pattern as `StoragePort` for document storage):

| Environment | Adapter | Config |
|---|---|---|
| `CHAT_STORAGE_BACKEND=local` | `LocalChatStorageAdapter` | Stores under `data/chat_attachments/<org_id>/<channel_id>/` |
| `CHAT_STORAGE_BACKEND=s3` | `S3ChatStorageAdapter` | Stores at `s3://<S3_BUCKET_CHAT>/chat/<org_id>/<channel_id>/<filename>` |

### Attachment Fields

```
MessageAttachment {
  id: ID!
  filename: String!
  mimeType: String!
  sizeBytes: Int!
  signedUrl: String!        # Time-limited URL (15 min); refreshed on demand
  thumbnailUrl: String      # For images only
  uploadedAt: DateTime!
  uploadedBy: User!
}
```

### File Type & Size Limits

| Limit | Value |
|---|---|
| Maximum file size | 50 MB |
| Allowed MIME types | All except executable binaries (`.exe`, `.bat`, `.sh`, `.ps1`) |
| Maximum attachments per message | 10 |

### Local Serving (Development)

The FastAPI app serves local attachments at `/media/chat/<org_id>/<channel_id>/<filename>` via a static file route. Access is gated by JWT authentication — unauthenticated requests return 401.

### Signed URL (Production / S3)

S3 presigned GET URLs are valid for **15 minutes**. The `signedUrl` field is computed at query time and should not be cached by the client for longer than 10 minutes.

---

## 7. Presence Model

### Presence States

| State | Description |
|---|---|
| `ONLINE` | Active within the last 5 minutes |
| `AWAY` | Last active 5–30 minutes ago |
| `OFFLINE` | Last active more than 30 minutes ago or explicitly set offline |

### Implementation

- Clients send a **heartbeat** WebSocket message every **60 seconds** while the app is open.
- Backend stores `last_seen` timestamp per user per org in Redis (TTL 5 minutes).
- `PresenceService.update_presence(user_id, org_id)` updates the Redis key on each heartbeat.
- `PresenceService.get_presence(user_ids)` batch-reads Redis to return current states.
- `presenceChanged(orgId)` subscription notifies all org members when a user's state changes.

### Presence Fields

```
Presence {
  user: User!
  status: PresenceStatus!   # ONLINE | AWAY | OFFLINE
  lastSeen: DateTime!
}
```

---

## 8. Read State & Unread Counts

- `ReadState` tracks the ID of the last message a user read in a channel or conversation.
- `unreadCount` on `Channel` / `DirectConversation` is computed as the number of messages after the last-read cursor.
- Clients call `markRead(channelId, messageId)` mutation when the user views a channel.
- Read state is stored per `(user_id, channel_id)` in the `channel_read_states` table.

---

## 9. Retention, Compliance & eDiscovery

### Soft-Delete Only

**No chat message or attachment is ever hard-deleted.** The `deleted_at` column indicates deletion. The application always filters `WHERE deleted_at IS NULL` for normal reads, but the data is preserved for compliance.

### Retention Policy

- Default: **7 years** (configurable per org, minimum 1 year).
- A Celery beat task runs weekly and flags messages older than the retention window for review.
- Only a `system:admin` superuser can approve hard-deletion after the retention period, and only via an explicit admin API call that generates its own audit log entry.

### eDiscovery Export

Org admins (role: `org:admin`) can request a chat history export:

- **API**: `POST /api/v1/admin/chat/export` with `{ org_id, from_dt, to_dt, format: "ndjson"|"csv" }`
- Returns an async job ID; status polled via `GET /api/v1/admin/chat/export/{job_id}`.
- On completion, a signed download URL is returned.
- Export includes: all messages (including deleted), all edits, all attachments metadata, all audit events.
- Export is itself logged in the immutable audit log.

### Audit Trail

Every chat action is recorded in `immutable_audit_log`:

| Action | `action_type` |
|---|---|
| Message sent | `chat.message.created` |
| Message edited | `chat.message.edited` |
| Message deleted | `chat.message.deleted` |
| Channel created | `chat.channel.created` |
| Channel archived | `chat.channel.archived` |
| Member joined | `chat.channel.member_joined` |
| Member left/removed | `chat.channel.member_left` |
| Attachment uploaded | `chat.attachment.uploaded` |
| eDiscovery export | `chat.export.created` |

---

## 10. RBAC & Feature-Flag Gating

### Feature Gate

All chat endpoints and GraphQL resolvers check `require_credits("chat")`. If the org's plan does not include `chat` in its allowed feature list, a `HTTP 402` / `PaymentRequiredError` is returned.

### Chat Permissions

| Permission | Who | What |
|---|---|---|
| `chat:read` | All org members with any role | View channels they are members of; read messages |
| `chat:write` | All org members with any role | Send messages, edit own messages, react |
| `chat:manage` | `org:admin` or explicit grant | Create/archive channels, remove members, delete any message, run exports |

### Default Role Mapping

| LedgerMind Role | `chat:read` | `chat:write` | `chat:manage` |
|---|---|---|---|
| `org:admin` | ✓ | ✓ | ✓ |
| `entity:controller` | ✓ | ✓ | ✗ |
| `team:accountant` | ✓ | ✓ | ✗ |
| `team:viewer` | ✓ | ✗ | ✗ |
| `audit:reader` | ✓ | ✗ | ✗ |

---

## 11. Rate Limiting & Anti-Spam

| Limit | Value |
|---|---|
| Messages per user per channel per minute | 30 |
| Messages per user per org per minute | 60 |
| Attachment uploads per user per day | 200 |
| Channel creates per org per day | 20 |

Rate limits are enforced via Redis sliding-window counters. Exceeding a limit returns `HTTP 429` / `RateLimitError` GraphQL error.

---

## 12. GraphQL API Reference

### Types

```graphql
type Channel implements Node {
  id: ID!
  org: Organisation!
  name: String!
  displayName: String!
  description: String
  type: ChannelType!
  topic: String
  isArchived: Boolean!
  createdBy: User!
  createdAt: DateTime!
  members(first: Int, after: String): ChannelMemberConnection!
  messages(first: Int, after: String, last: Int, before: String): MessageConnection!
  unreadCount: Int!
  lastMessage: Message
}

type Message implements Node {
  id: ID!
  author: User!
  content: String!
  attachments: [MessageAttachment!]!
  replyTo: Message
  threadCount: Int!
  editedAt: DateTime
  deletedAt: DateTime
  isDeleted: Boolean!
  createdAt: DateTime!
}

type DirectConversation implements Node {
  id: ID!
  type: ConversationType!
  participants: [User!]!
  name: String
  messages(first: Int, after: String, last: Int, before: String): MessageConnection!
  unreadCount: Int!
  lastMessage: Message
  createdAt: DateTime!
}

enum ChannelType { PUBLIC PRIVATE ANNOUNCEMENT }
enum ConversationType { DM GROUP_DM }
enum PresenceStatus { ONLINE AWAY OFFLINE }
```

### Queries

```graphql
type Query {
  channels(orgId: ID!, first: Int, after: String): ChannelConnection!
  channel(id: ID!): Channel
  messages(channelId: ID!, first: Int, after: String, last: Int, before: String): MessageConnection!
  directConversations(orgId: ID!, first: Int, after: String): DirectConversationConnection!
  presence(orgId: ID!, userIds: [ID!]!): [Presence!]!
}
```

### Mutations

```graphql
type Mutation {
  createChannel(input: CreateChannelInput!): CreateChannelPayload!
  archiveChannel(channelId: ID!): ArchiveChannelPayload!
  joinChannel(channelId: ID!): JoinChannelPayload!
  leaveChannel(channelId: ID!): LeaveChannelPayload!
  sendMessage(input: SendMessageInput!): SendMessagePayload!
  editMessage(messageId: ID!, content: String!): EditMessagePayload!
  deleteMessage(messageId: ID!): DeleteMessagePayload!
  markRead(channelId: ID!, messageId: ID!): MarkReadPayload!
  uploadAttachment(input: UploadAttachmentInput!): AttachmentUploadToken!
  confirmAttachment(attachmentId: ID!): ConfirmAttachmentPayload!
  createDirectConversation(participantIds: [ID!]!): CreateDMPayload!
}
```

### Subscriptions

```graphql
type Subscription {
  messageAdded(channelId: ID!): Message!
  messageEdited(channelId: ID!): Message!
  messageDeleted(channelId: ID!): MessageDeletedEvent!
  presenceChanged(orgId: ID!): PresenceEvent!
  channelUpdated(orgId: ID!): Channel!
  typingIndicator(channelId: ID!): TypingEvent!
}
```

---

## 13. Database Schema

```sql
-- Channels
CREATE TABLE chat_channels (
  id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id          UUID NOT NULL REFERENCES organisations(id),
  name            VARCHAR(80) NOT NULL,
  display_name    VARCHAR(255) NOT NULL,
  description     TEXT,
  type            VARCHAR(20) NOT NULL DEFAULT 'PUBLIC',
  topic           VARCHAR(255),
  is_archived     BOOLEAN NOT NULL DEFAULT FALSE,
  created_by      UUID NOT NULL REFERENCES users(id),
  created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
  archived_at     TIMESTAMPTZ,
  UNIQUE (org_id, name)
);

-- Channel members
CREATE TABLE chat_channel_members (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  channel_id  UUID NOT NULL REFERENCES chat_channels(id),
  user_id     UUID NOT NULL REFERENCES users(id),
  role        VARCHAR(20) NOT NULL DEFAULT 'MEMBER',
  joined_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
  left_at     TIMESTAMPTZ,
  UNIQUE (channel_id, user_id)
);

-- Direct conversations
CREATE TABLE chat_conversations (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id      UUID NOT NULL REFERENCES organisations(id),
  type        VARCHAR(20) NOT NULL DEFAULT 'DM',
  name        VARCHAR(255),
  created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Conversation participants
CREATE TABLE chat_conversation_members (
  conversation_id  UUID NOT NULL REFERENCES chat_conversations(id),
  user_id          UUID NOT NULL REFERENCES users(id),
  joined_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
  left_at          TIMESTAMPTZ,
  PRIMARY KEY (conversation_id, user_id)
);

-- Messages (unified for channels and DMs)
CREATE TABLE chat_messages (
  id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id           UUID NOT NULL REFERENCES organisations(id),
  channel_id       UUID REFERENCES chat_channels(id),
  conversation_id  UUID REFERENCES chat_conversations(id),
  author_id        UUID NOT NULL REFERENCES users(id),
  content          TEXT NOT NULL,
  reply_to_id      UUID REFERENCES chat_messages(id),
  thread_count     INT NOT NULL DEFAULT 0,
  edited_at        TIMESTAMPTZ,
  deleted_at       TIMESTAMPTZ,
  created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
  -- Exactly one of channel_id or conversation_id must be set
  CHECK ((channel_id IS NULL) != (conversation_id IS NULL))
);

-- Message edits (history)
CREATE TABLE chat_message_edits (
  id                UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  message_id        UUID NOT NULL REFERENCES chat_messages(id),
  previous_content  TEXT NOT NULL,
  edited_by         UUID NOT NULL REFERENCES users(id),
  edited_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Attachments
CREATE TABLE chat_attachments (
  id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id        UUID NOT NULL REFERENCES organisations(id),
  message_id    UUID REFERENCES chat_messages(id),
  filename      VARCHAR(255) NOT NULL,
  mime_type     VARCHAR(128) NOT NULL,
  size_bytes    BIGINT NOT NULL,
  storage_path  TEXT NOT NULL,
  uploaded_by   UUID NOT NULL REFERENCES users(id),
  uploaded_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
  confirmed_at  TIMESTAMPTZ
);

-- Read state
CREATE TABLE chat_read_states (
  user_id             UUID NOT NULL REFERENCES users(id),
  channel_id          UUID REFERENCES chat_channels(id),
  conversation_id     UUID REFERENCES chat_conversations(id),
  last_read_message_id UUID REFERENCES chat_messages(id),
  updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (user_id, COALESCE(channel_id, conversation_id))
);
```

---

## 14. Backend Service Architecture

```
application/services/chat_service.py        # Channels, membership, messages, read state
application/services/presence_service.py   # Heartbeat, Redis TTL, presence queries
application/services/attachment_service.py # Upload pipeline, signed URLs
application/ports/chat_storage_port.py     # ABC: upload, get_signed_url, delete
infrastructure/chat/local_storage.py       # Local disk adapter
infrastructure/chat/s3_storage.py          # S3 adapter
api/v1/chat.py                             # REST endpoints (channels, messages)
api/graphql/types/chat.py                  # Strawberry types + resolvers
api/graphql/resolvers/subscriptions.py     # messageAdded, presenceChanged, etc.
```

### Dependency Injection

`ChatStoragePort` is selected at startup based on `CHAT_STORAGE_BACKEND` env var and injected into `AttachmentService` via `AdapterRegistry`.

---

## 15. Push Notifications

When a new message is sent to a channel:

1. Backend `ChatService.send_message()` enqueues a Celery task `send_push_notifications`.
2. The task queries `push_tokens` table for all channel members who are OFFLINE and have a registered device token.
3. Sends to Expo Push Notification service (`https://exp.host/--/api/v2/push/send`).
4. Expo routes to APNs (iOS) or FCM (Android).

### Push Token Registration

Mobile client registers its Expo push token via:

```graphql
mutation RegisterPushToken($token: String!, $platform: String!) {
  registerPushToken(token: $token, platform: $platform) { success }
}
```

Tokens are stored in `push_tokens(user_id, org_id, token, platform, created_at)` and deregistered on logout.
