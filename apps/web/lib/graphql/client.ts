/**
 * GraphQL_Client — the typed urql {@link Client} wiring.
 *
 * This module builds the urql client that every dashboard view talks to. It is
 * the single outbound port toward spec-3's `POST /graphql`, and it enforces the
 * two cross-cutting invariants of the Web_App at the transport boundary:
 *
 * 1. **Identity + scope are attached by the client, never by a view.** Every
 *    request carries `Authorization: Bearer <token>` from the `Auth_Session`
 *    (Req 1.1), and every operation that accepts a `tenantId` argument is
 *    supplied the live `Active_Tenant_Context` (Req 1.2, 5.5). A view cannot
 *    forge or omit either.
 * 2. **Superseded responses are never rendered.** Each request is stamped with
 *    the live request **epoch** at send time; on the way back, a response whose
 *    stamped epoch no longer matches the live epoch is dropped (replaced with a
 *    superseded marker) so it can never render as current data (Req 1.7, 5.3).
 *
 * It also classifies failures: a `401`-class result invokes `onAuthError()` to
 * drive the unauthenticated state (Req 1.3), while a `403`-class result flows
 * through unchanged so the calling view can render an inline access-denied
 * state and retain itself (Req 1.4) — that classification is performed by the
 * operation layer's {@link classifyError}.
 *
 * Wiring strategy (urql v5):
 * - The bearer is attached via a per-request `fetchOptions` thunk that reads
 *   `getToken()` at fetch time, so a superseded token is never reused.
 * - A single {@link mapExchange} performs the tenant injection + epoch stamp on
 *   the way out (`onOperation`) and the epoch guard + auth side effect on the
 *   way back (`onResult`).
 */

import {
  CombinedError,
  cacheExchange,
  createClient,
  fetchExchange,
  makeOperation,
  mapExchange,
  type Client,
  type Operation,
  type OperationResult,
} from "urql";
import type { DocumentNode, OperationDefinitionNode } from "graphql";

import { classifyError } from "./operations";

/** The default GraphQL endpoint; overridable per deployment via the env var. */
const DEFAULT_GRAPHQL_URL = process.env.NEXT_PUBLIC_GRAPHQL_URL ?? "http://jae.local:8000/graphql";

/**
 * The live-state accessors and side effects the client depends on. The provider
 * (see `(dashboard)/providers.tsx`) backs these with refs into the
 * `Auth_Session` and `Active_Tenant_Context` so the client instance is stable
 * while always reading the current token / tenant / epoch.
 */
export interface GraphQLClientDeps {
  /** The current bearer token, or `null` when no session is held (Req 1.1). */
  getToken(): string | null;
  /** The live Active_Tenant_Context tenant id (Req 1.2, 5.5). */
  getTenantId(): string;
  /** The live request epoch, bumped on every session/context change (Req 1.7). */
  getEpoch(): number;
  /** Invoked when a `401`-class Authentication_Error is received (Req 1.3). */
  onAuthError(): void;
  /** Attach the catalog tenant header for canonical external-auth requests. */
  attachTenantHeader?: boolean;
  /** Optional endpoint override; defaults to {@link DEFAULT_GRAPHQL_URL}. */
  url?: string;
}

/** The context key under which a request's send-time epoch is stamped. */
interface EpochContext {
  epoch?: number;
}

/**
 * Decide whether a GraphQL document declares a `$tenantId` operation variable.
 *
 * The tenant exchange injects the Active_Tenant_Context only into operations
 * that actually accept it (Req 1.2) — every spec-3 tenant-scoped operation
 * declares `$tenantId: ID!`. We inspect the document's operation definitions
 * rather than guessing from the field name, so a non-tenant operation is left
 * untouched.
 */
export function operationAcceptsTenant(query: DocumentNode): boolean {
  return query.definitions.some((definition) => {
    if (definition.kind !== "OperationDefinition") {
      return false;
    }
    const operation = definition as OperationDefinitionNode;
    return (operation.variableDefinitions ?? []).some(
      (variable) => variable.variable.name.value === "tenantId",
    );
  });
}

/**
 * A superseded {@link OperationResult}: the stale data is discarded and a
 * recognizable network-tier error is substituted so the operation layer never
 * returns stale data to a view (Req 1.7, 5.3). The view for the superseding
 * epoch has already issued its own fresh request, so dropping this one is safe.
 */
function supersededResult(result: OperationResult): OperationResult {
  return {
    ...result,
    data: undefined,
    error: new CombinedError({
      networkError: new Error("Superseded by a newer session or tenant context"),
    }),
  };
}

/**
 * Build the typed urql {@link Client}.
 *
 * Postconditions (mirroring the design):
 * - Every outbound operation carries `Authorization: Bearer getToken()` (Req
 *   1.1) and, when it accepts `tenantId`, the value `getTenantId()` (Req 1.2,
 *   5.5).
 * - Each request records `e = getEpoch()`; a result is delivered to the caller
 *   iff `e === getEpoch()` at receipt, else it is dropped (Req 1.7, 5.3).
 * - A `401` invokes `onAuthError()` (Req 1.3); a `403` flows through so the view
 *   renders inline access-denied without unmounting (Req 1.4).
 * - Monetary fields remain `MonetaryString`s — decoding (string-only, never
 *   `Number()`) is owned by the operation/codec layer (Req 1.5, 1.6).
 */
export function createGraphQLClient(deps: GraphQLClientDeps): Client {
  const { getToken, getTenantId, getEpoch, onAuthError } = deps;

  const decorateExchange = mapExchange({
    // On the way out: inject the active tenant and stamp the live epoch.
    onOperation(operation: Operation): Operation {
      if (operation.kind === "teardown") {
        return operation;
      }

      const variables = operationAcceptsTenant(operation.query)
        ? { ...operation.variables, tenantId: getTenantId() }
        : operation.variables;

      return makeOperation(operation.kind, { ...operation, variables }, {
        ...operation.context,
        epoch: getEpoch(),
      } as Operation["context"] & EpochContext);
    },
    // On the way back: drop a superseded response, else fire the auth side
    // effect for a 401. A 403 (authorization) is intentionally left to the view.
    onResult(result: OperationResult): OperationResult {
      const stampedEpoch = (result.operation.context as EpochContext).epoch;
      if (typeof stampedEpoch === "number" && stampedEpoch !== getEpoch()) {
        return supersededResult(result);
      }

      if (result.error && classifyError(result.error).kind === "authentication") {
        onAuthError();
      }

      return result;
    },
  });

  return createClient({
    url: deps.url ?? DEFAULT_GRAPHQL_URL,
    // Re-evaluated per request so the bearer always reflects the live session
    // and a superseded token is never reused (Req 1.1, 1.7).
    fetchOptions: (): RequestInit => {
      const token = getToken();
      const tenantId = getTenantId();
      return token
        ? {
            headers: {
              Authorization: `Bearer ${token}`,
              ...(deps.attachTenantHeader && tenantId ? { "x-tenant-id": tenantId } : {}),
            },
          }
        : {};
    },
    exchanges: [decorateExchange, cacheExchange, fetchExchange],
  });
}
