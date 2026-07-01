"use client";

/**
 * Documents route — the launcher for the `Document_Viewer`
 * (design Directory Layout: `app/(dashboard)/documents/page.tsx`).
 *
 * Viewing a private document is a complex viewing task presented in a Slideover
 * (Req 7.1, 11.1). This page is the reachable sidebar entry point so the
 * `Document_Viewer` (task 12.1) is not orphaned; the viewer owns SAS_URL
 * fetching, expiry-driven refetch, and the access-denied path. The document id
 * is captured here and handed to {@link useDocumentViewer}; the active tenant is
 * injected by the GraphQL client exchange, and the viewer loads only through the
 * SAS-issued `authorizedUrl` (Req 11.5).
 *
 * Focus returns to the launching control when the Slideover is dismissed
 * (Req 7.5): the opener button is passed to `openDocument`.
 */

import { useRef, useState } from "react";

import { useDocumentViewer } from "@/components/document-viewer";

export default function DocumentsPage(): React.JSX.Element {
  const viewer = useDocumentViewer();
  const [documentId, setDocumentId] = useState("");
  const openerRef = useRef<HTMLButtonElement | null>(null);

  const trimmedId = documentId.trim();
  const canOpen = trimmedId !== "";

  return (
    <section className="space-y-4">
      <header>
        <h1 className="text-xl font-semibold text-ink">Documents</h1>
        <p className="text-sm text-muted">
          Securely open a private financial document through a short-lived
          authorized URL scoped to the active context.
        </p>
      </header>

      <div className="space-y-3 rounded-md border border-border bg-surface p-6">
        <div className="space-y-1">
          <label htmlFor="document-id" className="text-sm font-medium text-ink">
            Document ID
          </label>
          <input
            id="document-id"
            type="text"
            value={documentId}
            onChange={(event) => setDocumentId(event.target.value)}
            placeholder="e.g. doc_01H…"
            className="w-full rounded-md border border-border bg-surface px-3 py-1.5 font-mono text-sm text-ink"
          />
        </div>
        <button
          ref={openerRef}
          type="button"
          disabled={!canOpen}
          onClick={() =>
            void viewer.openDocument(trimmedId, openerRef.current ?? undefined)
          }
          className="rounded-md bg-accent px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
        >
          Open document
        </button>
      </div>
    </section>
  );
}
