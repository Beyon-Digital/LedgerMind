"use client";

/**
 * Document_Viewer — securely open a private financial document in a Slideover
 * (design Component 12, Requirement 11).
 *
 * Responsibilities:
 * - Obtain a `SAS_URL` via `getPrivateDocumentUrl` for the document and the
 *   `Active_Tenant_Context`, then open the document in a `Slideover` (Req 11.1).
 *   The tenant scope is injected by the GraphQL client exchange, so the viewer
 *   only supplies the `documentId`.
 * - Use the returned `authorizedUrl` to load the document and retain the
 *   returned `expiresAt` in a per-document cache (Req 11.2).
 * - When `now ≥ expiresAt`, treat the cached `SAS_URL` as expired and request a
 *   fresh one via `getPrivateDocumentUrl` before attempting to load again
 *   (Req 11.3).
 * - On an `Authorization_Error`, show an access-denied message and do NOT
 *   attempt to load the document (Req 11.4).
 * - Load a private document ONLY through a `getPrivateDocumentUrl`-issued
 *   `SAS_URL`; never construct a direct blob URL (Req 11.5). The `authorizedUrl`
 *   is passed verbatim as the frame `src` and is the only URL the viewer loads.
 *
 * The load-bearing SAS-expiry algorithm is expressed as the pure {@link isExpired}
 * predicate so it can be exercised across arbitrary clocks by the Property 13
 * test (task 12.2), independent of React and the network.
 */

import { useCallback, useRef } from "react";
import { useClient } from "urql";

import { useOverlays } from "./overlay-provider";
import { getPrivateDocumentUrl } from "../lib/graphql/operations";
import type { ResultErrorKind, SecureUrlResult } from "../lib/graphql/types";

/**
 * Whether a cached `SAS_URL` with the given ISO-8601 `expiresAt` is expired at
 * `now` (epoch milliseconds). The URL is expired when `now` reaches or passes
 * `expiresAt` (Req 11.3). An `expiresAt` that cannot be parsed is treated as
 * expired so the viewer refetches rather than replaying an indeterminate URL.
 */
export function isExpired(expiresAt: string, now: number): boolean {
  const expiry = Date.parse(expiresAt);
  if (Number.isNaN(expiry)) {
    return true;
  }
  return now >= expiry;
}

/** Human-readable copy for a classified failure other than authorization. */
function loadErrorMessage(kind: ResultErrorKind): string {
  if (kind === "authentication") {
    return "Your session is no longer valid. Please sign in again.";
  }
  return "We couldn't open this document. Please try again.";
}

/** The access-denied panel shown for an Authorization_Error (Req 11.4). */
function AccessDenied(): React.JSX.Element {
  return (
    <div
      data-document-viewer="access-denied"
      role="alert"
      className="flex h-full flex-col gap-2"
    >
      <h2 className="text-sm font-semibold text-ink">Access denied</h2>
      <p className="text-sm text-danger">
        You do not have permission to view this document in the current context.
      </p>
    </div>
  );
}

/** A non-authorization load failure panel; the document is not loaded. */
function LoadError({ kind }: { kind: ResultErrorKind }): React.JSX.Element {
  return (
    <div
      data-document-viewer="error"
      role="alert"
      className="flex h-full flex-col gap-2"
    >
      <h2 className="text-sm font-semibold text-ink">Unable to open document</h2>
      <p className="text-sm text-danger">{loadErrorMessage(kind)}</p>
    </div>
  );
}

/**
 * The document surface. It loads the private document ONLY through the
 * `getPrivateDocumentUrl`-issued `authorizedUrl` (Req 11.5): the value is passed
 * straight to the frame `src` and the viewer never derives a blob URL.
 */
export function DocumentFrame({
  documentId,
  authorizedUrl,
}: {
  documentId: string;
  authorizedUrl: string;
}): React.JSX.Element {
  return (
    <div
      data-document-viewer="frame"
      data-document-id={documentId}
      className="flex h-full flex-col gap-2"
    >
      <h2 className="text-sm font-semibold text-ink">Document</h2>
      <iframe
        title={`Document ${documentId}`}
        src={authorizedUrl}
        data-authorized-url={authorizedUrl}
        className="h-full w-full flex-1 rounded-md border border-border bg-surface"
      />
    </div>
  );
}

/** The imperative Document_Viewer API returned by {@link useDocumentViewer}. */
export interface DocumentViewerApi {
  /**
   * Obtain a fresh-or-cached `SAS_URL` for `documentId` scoped to the active
   * tenant and open the document in a Slideover (Req 11.1). Focus returns to
   * `opener` on dismiss when provided.
   */
  openDocument(documentId: string, opener?: HTMLElement): Promise<void>;
}

export interface UseDocumentViewerOptions {
  /**
   * Current-time source in epoch milliseconds, defaulting to `Date.now`. Exists
   * so the SAS-expiry decision can be driven by a faked clock in tests.
   */
  now?: () => number;
}

/**
 * The Document_Viewer controller. Holds a per-document `SAS_URL` cache and
 * exposes {@link DocumentViewerApi.openDocument}, which implements the
 * design's SAS-expiry algorithm: refetch when the cache is empty or expired
 * (Req 11.3), classify an Authorization_Error into an access-denied view
 * without loading (Req 11.4), retain the returned `expiresAt` (Req 11.2), and
 * load strictly through the returned `authorizedUrl` (Req 11.5).
 */
export function useDocumentViewer(
  options?: UseDocumentViewerOptions,
): DocumentViewerApi {
  const client = useClient();
  const overlays = useOverlays();
  const cacheRef = useRef<Map<string, SecureUrlResult>>(new Map());
  const nowRef = useRef(options?.now ?? (() => Date.now()));
  nowRef.current = options?.now ?? nowRef.current;

  const openDocument = useCallback(
    async (documentId: string, opener?: HTMLElement) => {
      const cache = cacheRef.current;
      const cached = cache.get(documentId);

      // Refetch when there is no cached SAS_URL or the cached one is expired,
      // before any load attempt (Req 11.3).
      if (!cached || isExpired(cached.expiresAt, nowRef.current())) {
        const result = await getPrivateDocumentUrl(client, { documentId });

        if (!result.ok) {
          if (result.kind === "authorization") {
            // Access denied — do not load the document (Req 11.4).
            overlays.openSlideover(<AccessDenied />, opener);
            return;
          }
          overlays.openSlideover(<LoadError kind={result.kind} />, opener);
          return;
        }

        // Retain the returned expiresAt for future expiry checks (Req 11.2).
        cache.set(documentId, result.data);
      }

      const fresh = cache.get(documentId);
      if (!fresh) {
        return;
      }
      // Load only through the SAS-issued authorizedUrl (Req 11.5).
      overlays.openSlideover(
        <DocumentFrame documentId={documentId} authorizedUrl={fresh.authorizedUrl} />,
        opener,
      );
    },
    [client, overlays],
  );

  return { openDocument };
}
