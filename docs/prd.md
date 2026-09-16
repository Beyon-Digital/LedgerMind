# Technical Product Requirement Document (PRD) & System Architecture Specifications
**Project Codename:** Unified FinOps Engine
**Target Environment:** Microsoft Azure
**Architecture Pattern:** Polyglot Hexagonal Architecture (Ports and Adapters) with Event Sourcing & CQRS
## 1. System Topology & Azure Infrastructure Mapping

> **Implementation topology (post-unification, 2026-08):** the edge/ingestion
> tiers below are served by ONE Rust binary — `apps/core` (axum GraphQL
> perimeter, native CQRS ledger, document vault, `/ws/chat`, dsir copilot).
> The former Python inbound adapter and the gRPC hop to a separate ledger pod
> are retired; `ledger::commit` executes validation, event append, and
> projections in a single transaction. Authoritative layout: root `AGENTS.md`;
> port history: `.kiro/specs/unified-core-port/`. The remainder of this
> section is retained as the original design record.

The platform decouples edge network traffic, AI ingestion pipelines, and asynchronous communication workflows from the transactional core ledger. The infrastructure maps across three tiers: routing, computing, and data storage.
```
       [ Client Browser / UI App ]
                   │
                   ▼  (HTTPS / WSS via Azure Front Door)
     ┌────────────────────────────────────────────────────────┐
     │           Azure Kubernetes Service (AKS) Cluster      │
     │                                                        │
     │  ┌────────────────────────┐    ┌────────────────────┐  │
     │  │ Python Inbound Adapter │    │ Rust Core Ledger   │  │
     │  │ (FastAPI App Instances)│───>│ (Transactional Pod)│  │
     │  └────────────────────────┘    └────────────────────┘  │
     │         │              │                 │             │
     └─────────┼──────────────┼─────────────────┼─────────────┘
               │              │                 │
               ▼              ▼                 ▼
      [Azure Blob Storage] [Azure Redis] [Azure DB for PostgreSQL]
      (Private PDF Vault)  (Pub/Sub DMs) (Isolated Event Store)

```
### 1.1 Compute Layer
 * **API / AI / WebSockets Pods (Python 3.11+ / FastAPI):** Runs asynchronous network tasks. Handles GraphQL execution, third-party webhook ingestion (Stripe, Razorpay), visual document tokenization, and WebSocket stream orchestration. Scaled via Horizontal Pod Autoscaler (HPA) targeting memory metrics and active socket connections.
 * **Core Ledger Pods (Rust 1.80+):** Computes ledger math, checks accounting constraints, handles cryptographic signing of events, and executes projection processing. Communicates internally via gRPC over HTTP/2. Scaled via HPA targeting CPU utilization.
### 1.2 Storage & Caching Layer
 * **Azure Database for PostgreSQL Flexible Server:** Configured with two isolated environments:
   * *Global Catalog Instance:* Stores identity records, user accounts, security tokens, and internal multi-tenant routing paths.
   * *Tenant Storage Pool:* Houses separated database schemas (for startups) or dedicated server instances (for enterprise accounts). Each database contains an append-only event log alongside its materialized read-model tables.
 * **Azure Blob Storage:** Object repository for raw financial documentation (such as invoices, receipts, and bank statements). Configured with **Private Access Only**. Files are accessible solely via dynamically generated Shared Access Signature (SAS) tokens that expire automatically after 15 minutes.
 * **Azure Cache for Redis (Premium Tier):** In-memory processing layer handling active WebSocket session tables, ephemeral identity validation records, and pub/sub message distribution across Python cluster nodes.
## 2. Multi-Tenant Data Models & Schema Design
Data isolation operates via a dual-layered catalog architecture. Identity configurations live inside the shared Global System database, while active transactional financial events reside inside separate schema instances.
### 2.1 Global System Database (Shared IAM & Chat Matrix)
```sql
-- Schema: global_catalog
CREATE EXTENSION IF NOT EXISTS "uuid-ossp";

CREATE TYPE tenant_tier AS ENUM ('STARTUP_POOL', 'ENTERPRISE_SILO');
CREATE TYPE user_role   AS ENUM ('SYSTEM_ADMIN', 'COMPANY_OWNER', 'FINANCE_MANAGER', 'DATA_ENTRY', 'EXTERNAL_AUDITOR', 'CA_PARTNER');

CREATE TABLE tenants (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    name VARCHAR(255) NOT NULL,
    tier tenant_tier NOT NULL DEFAULT 'STARTUP_POOL',
    db_connection_string TEXT NULL, -- Populated strictly for ENTERPRISE_SILO
    target_schema_name VARCHAR(63) NOT NULL,
    region VARCHAR(31) NOT NULL DEFAULT 'eastus2',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE users (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    email VARCHAR(255) UNIQUE NOT NULL,
    password_hash VARCHAR(255) NOT NULL,
    first_name VARCHAR(100) NOT NULL,
    last_name VARCHAR(100) NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE tenant_assignments (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    tenant_id UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    assigned_role user_role NOT NULL,
    granted_scopes TEXT[] NOT NULL, -- Array strings: e.g., ['ledger:write', 'invoice:approve']
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_user_tenant_assignment UNIQUE (user_id, tenant_id)
);

CREATE TABLE internal_dms (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    channel_key VARCHAR(255) UNIQUE NOT NULL, -- Generated format: "chat:dm:alpha_sorted_uuid1:alpha_sorted_uuid2"
    sender_id UUID NOT NULL REFERENCES users(id),
    recipient_id UUID NOT NULL REFERENCES users(id),
    encrypted_payload TEXT NOT NULL, -- AES-256 encrypted string contents
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_tenant_assignments_user ON tenant_assignments(user_id);
CREATE INDEX idx_internal_dms_channel ON internal_dms(channel_key);

```
### 2.2 Isolated Tenant Database Schema (Appended Ledger & Analytics)
*This schema repeats across separate runtime target namespaces (tenant_schema_prod_uuid) inside the operational environment.*
```sql
-- Schema: tenant_schema_template
CREATE TABLE events (
    id BIGSERIAL PRIMARY KEY,
    event_id UUID UNIQUE NOT NULL DEFAULT uuid_generate_v4(),
    aggregate_type VARCHAR(63) NOT NULL, -- 'LEDGER', 'INVOICE', 'TRANSACTION'
    aggregate_id UUID NOT NULL,
    version INT NOT NULL,
    event_type VARCHAR(63) NOT NULL, -- 'JOURNAL_ENTRY_POSTED', 'TRANSACTION_MATCHED'
    data JSONB NOT NULL, -- Structural payload matching the event schema
    metadata JSONB NOT NULL, -- Tracing metadata: user_id, ip_address, request_id, api_scope
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_aggregate_version UNIQUE (aggregate_id, version)
);

CREATE TABLE chart_of_accounts (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    account_number VARCHAR(31) UNIQUE NOT NULL,
    account_name VARCHAR(127) NOT NULL,
    account_type VARCHAR(63) NOT NULL, -- 'ASSET', 'LIABILITY', 'EQUITY', 'REVENUE', 'EXPENSE'
    current_balance NUMERIC(28, 4) NOT NULL DEFAULT 0.0000,
    is_active BOOLEAN NOT NULL DEFAULT TRUE
);

CREATE TABLE projected_ledger_entries (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    source_event_id UUID NOT NULL,
    journal_entry_id UUID NOT NULL,
    account_id UUID NOT NULL REFERENCES chart_of_accounts(id),
    debit_amount NUMERIC(28, 4) NOT NULL DEFAULT 0.0000,
    credit_amount NUMERIC(28, 4) NOT NULL DEFAULT 0.0000,
    description TEXT,
    posted_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE bridge_messages (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    originating_firm_id UUID NOT NULL, -- ID linking to the partner CA firm network
    sender_id UUID NOT NULL,
    message_body TEXT NOT NULL,
    associated_entity_type VARCHAR(63), -- Optional lookup tracking context: 'TRANSACTION', 'INVOICE'
    associated_entity_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_events_search ON events(aggregate_id, version);
CREATE INDEX idx_ledger_accounts ON projected_ledger_entries(account_id, posted_at);

```
## 3. High-Performance API Protocols & Contracts
The application utilizes GraphQL at the client perimeter to allow complex front-end data fetching, while using gRPC internally to enable fast communication between the Python and Rust service components.
### 3.1 Perimeter Contract: GraphQL Schema
```graphql
schema {
  query: Query
  mutation: Mutation
}

type Query {
  getAccountBalances(tenantId: ID!): [AccountBalance!]!
  getTransactionLedger(tenantId: ID!, limit: Int!, offset: Int!): LedgerResult!
  getPrivateDocumentUrl(tenantId: ID!, documentId: ID!): SecureUrlResult!
}

type Mutation {
  bookManualJournalEntry(tenantId: ID!, input: JournalEntryInput!): TransactionStatus!
  overrideAiReconciliation(tenantId: ID!, input: ReconciliationOverrideInput!): ReconciliationStatus!
}

input JournalEntryInput {
  description: String!
  valueDate: String!
  lines: [JournalLineInput!]!
}

input JournalLineInput {
  accountNumber: String!
  debitAmount: String!  # String-encoded float to avoid IEEE-754 decimal rounding bugs
  creditAmount: String! # String-encoded float to avoid IEEE-754 decimal rounding bugs
}

input ReconciliationOverrideInput {
  bankTransactionId: UUID!
  matchedSystemEntityId: UUID!
  overrideReason: String!
}

type AccountBalance {
  accountId: ID!
  accountNumber: String!
  accountName: String!
  balance: String!
}

type LedgerResult {
  totalCount: Int!
  entries: [LedgerEntry!]!
}

type LedgerEntry {
  id: ID!
  postedAt: String!
  description: String!
  debits: String!
  credits: String!
}

type SecureUrlResult {
  documentId: ID!
  authorizedUrl: String!
  expiresAt: String!
}

type TransactionStatus {
  success: Boolean!
  aggregateVersion: Int!
  errorDetails: String
}

type ReconciliationStatus {
  success: Boolean!
  reconciledAt: String!
}

scalar UUID

```
### 3.2 Internal Contract: gRPC Communication Definition (ledger.proto)
```protobuf
syntax = "proto3";

package ledger;

service CoreLedgerEngine {
  rpc CommitTransaction (CommitTransactionRequest) returns (CommitTransactionResponse);
  rpc RebuildProjections (RebuildRequest) returns (RebuildResponse);
}

message CommitTransactionRequest {
  string tenant_id = 1;
  string user_id = 2;
  string command_type = 3;
  string aggregate_id = 4;
  int32 expected_version = 5;
  string raw_json_payload = 6;
}

message CommitTransactionResponse {
  bool is_success = 1;
  int32 execution_code = 2;
  int32 dynamic_version = 3;
  string tracking_error = 4;
}

message RebuildRequest {
  string tenant_id = 1;
  string target_aggregate_id = 2;
}

message RebuildResponse {
  bool complete = 1;
  int64 total_events_reprocessed = 2;
}

```
### 3.3 Asynchronous Communication Layer: Real-Time WebSockets Interface
WebSocket interactions flow through specialized system event handlers. When connected, the communication engine processes messages structured under the following standard JSON wrappers:
#### Real-Time Firm-Tenant Bridge Payload
```json
{
  "action": "publish_message",
  "scope": "bridge",
  "authentication_token": "eyJhbGciOiJIUzI1NiIsIn...",
  "routing": {
    "tenant_id": "8c59f7b4-3b2d-4f1e-8e5c-7b9a6c1d2e3f",
    "ca_firm_id": "1a2b3c4d-5e6f-7a8b-9c0d-1e2f3a4b5c6d"
  },
  "payload": {
    "message_body": "Verification required for the target invoice line mismatch on Q2 vendor payout.",
    "associated_entity_type": "INVOICE",
    "associated_entity_id": "4f5e6d7c-8b9a-0e1f-2c3d-4e5f6a7b8c9d"
  }
}

```
#### User-to-User Internal Direct Message Payload
```json
{
  "action": "publish_message",
  "scope": "dm",
  "authentication_token": "eyJhbGciOiJIUzI1NiIsIn...",
  "routing": {
    "recipient_user_id": "9f8e7d6c-5b4a-3e2d-1c0b-9a8f7e6d5c4b"
  },
  "payload": {
    "encrypted_payload": "U2FsdGVkX19vK3Y4Y1h2OW...[AES-256 Text String]"
  }
}

```
## 4. Security Framework & Operational Protections
To prevent privilege escalation and secure direct object lookups, the platform enforces a strict security perimeter across data pipelines and operations.
### 4.1 BOLA Defenses & Multi-Tier Context Verification
The Python FastAPI ingestion layer uses an interceptor pattern to evaluate incoming requests. It checks the token configuration before extracting parameters from the client payload.
```python
import jwt
from fastapi import Depends, HTTPException, Security, status
from fastapi.security import HTTPBearer, HTTPAuthorizationCredentials
from typing import Dict, List

security_agent = HTTPBearer()

class ContextAuthorizationGuard:
    def __init__(self, required_scopes: List[str]):
        self.required_scopes = required_scopes

    async def __call__(self, credentials: HTTPAuthorizationCredentials = Security(security_agent)) -> Dict:
        try:
            payload = jwt.decode(credentials.credentials, "AZURE_KEY_VAULT_JWT_SIGNING_SECRET", algorithms=["HS256"])
        except jwt.PyJWTError:
            raise HTTPException(status_code=status.HTTP_401_UNAUTHORIZED, detail="Invalid token signature")

        user_context_mappings: List[Dict] = payload.get("tenant_mappings", [])
        requested_tenant_target = payload.get("active_tenant_context")

        # Step 1: Enforce Context Boundaries (BOLA Protection)
        matched_context = next((item for item in user_context_mappings if item["tenant_id"] == requested_tenant_target), None)
        if not matched_context:
            raise HTTPException(
                status_code=status.HTTP_403_FORBIDDEN, 
                detail="Security Context Violation: Access to requested tenant target denied."
            )

        # Step 2: Enforce Functional Scope Clearances (RBAC Validation)
        granted_scopes: List[str] = matched_context.get("scopes", [])
        for scope in self.required_scopes:
            if scope not in granted_scopes:
                raise HTTPException(
                    status_code=status.HTTP_403_FORBIDDEN, 
                    detail=f"Privilege Escalation Blocked: Missing operation scope [{scope}]"
                )

        return {
            "user_id": payload.get("sub"),
            "tenant_id": requested_tenant_target,
            "schema_name": matched_context.get("schema_name"),
            "scopes": granted_scopes
        }

```
### 4.2 Cryptographic Audit Logging
The Core Ledger service in Rust treats event entries as an append-only store. Each new event payload links to the prior entry by including its cryptographic hash in the event record metadata. This structural design pattern locks the history of entries against backward mutation attempts.
```rust
use serde::{Deserialize, Serialize};
use sha2::{Sha256, Digest};

#[derive(Serialize, Deserialize, Debug)]
pub struct TransactionEventMetadata {
    pub acting_user_id: String,
    pub request_trace_id: String,
    pub system_scope: String,
    pub previous_event_hash: String, // SHA-256 output of parent block record
}

pub fn generate_event_block_hash(
    aggregate_id: &str,
    version: i32,
    event_type: &str,
    raw_data: &str,
    previous_hash: &str
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(aggregate_id.as_bytes());
    hasher.update(version.to_be_bytes());
    hasher.update(event_type.as_bytes());
    hasher.update(raw_data.as_bytes());
    hasher.update(previous_hash.as_bytes());
    
    format!("{:x}", hasher.finalize())
}

```
## 5. Architectural Control Loops & Flow Control
To maintain transactional consistency across services, operations implement a strict **CQRS Event Loop Engine**. The framework separates transaction execution steps into decoupled operational commands and data projections.
```
[ FastAPI Port Adapter ]
          │
          │ (1) gRPC Command Delivery
          ▼
[ Rust Engine Core ] ──(2) Validate Constraints──> [ Check Rules ]
          │                                              │
          │ (3) Persist to Schema Event Table            ▼
          ├───> Append Event record ───────────────> (Fail / Abort)
          │
          │ (4) Internal Asynchronous Notification
          ▼
[ Projection Workers ] ──(5) Map Raw JSONB Payload──> [ Update Views ]

```
### 5.1 Step 1: Ingestion & Adapter Mapping
The client hits the FastAPI gateway via GraphQL mutations. The application parses external input payloads into micro-commands, extracts structural telemetry tokens from the session headers, and targets the gRPC channel context.
### 5.2 Step 2: Transaction Validation (The Core Domain)
The Rust engine receives the payload via the gRPC network channel. It pulls the current event history stream for the aggregate target ID to verify version tracking records. If the incoming version check does not match, the system aborts execution to prevent race condition write attempts.
### 5.3 Step 3: Persistence (The Write Database Engine)
The engine formats the dynamic domain payload into an immutable record object string. It writes this entry directly to the events data table inside the tenant's isolated data schema. This appends the transaction history log.
### 5.4 Step 4: System Propagation & Materialization (The Read Path)
Once the event log entry confirms a successful database write, the execution engine triggers background worker loops. These processes parse the event payload and run relational data updates against the target read tables (projected_ledger_entries, chart_of_accounts). This makes the modified financial states immediately available for fast frontend querying through the GraphQL API.
