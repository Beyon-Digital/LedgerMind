import { render, screen, waitFor } from "@testing-library/react";
import { type Client, Provider as UrqlProvider } from "urql";
import { describe, expect, it } from "vitest";

import {
  DocumentFrame,
  isExpired,
  useDocumentViewer,
  type UseDocumentViewerOptions,
} from "./document-viewer";
import { OverlayProvider } from "./overlay-provider";
import { AuthSessionProvider } from "../lib/auth/session";
import { TenantContextProvider } from "../lib/auth/tenant-context";

/**
 * Unit tests for the Document_Viewer (Requirements 11.1–11.5).
 *
 * Covers: the pure `isExpired` predicate boundary (11.3); opening a document
 * through the `getPrivateDocumentUrl`-issued `authorizedUrl` (11.1, 11.2, 11.5);
 * refetching once the cached `SAS_URL` has expired (11.3); and the
 * Authorization_Error access-denied path that never loads (11.4). The universal
 * expiry-refetch coverage lives in the Property 13 test (task 12.2).
 */

/** URL-safe base64 (no padding), mirroring a JWT segment. */
function base64Url(input: string): string {
  return Buffer.from(input, "utf-8")
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/** A minimal token with an active tenant context. */
function makeToken(): string {
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const payload = base64Url(
    JSON.stringify({
      active_tenant_context: "tenant-a",
      tenant_mappings: [{ tenant_id: "tenant-a", label: "Acme", scopes: [] }],
    }),
  );
  return `${header}.${payload}.sig`;
}

/** A fake urql `Client` that returns queued query outcomes and counts calls. */
function makeClient(outcomes: Array<{ data?: unknown; error?: unknown }>): {
  client: Client;
  calls: () => number;
} {
  let index = 0;
  const client = {
    query: () => {
      const outcome = outcomes[Math.min(index, outcomes.length - 1)] ?? {};
      index += 1;
      return { toPromise: async () => outcome };
    },
  } as unknown as Client;
  return { client, calls: () => index };
}

/** A secure-url payload wrapper for the `getPrivateDocumentUrl` query. */
function secureUrl(authorizedUrl: string, expiresAt: string) {
  return {
    data: {
      getPrivateDocumentUrl: {
        documentId: "doc-1",
        authorizedUrl,
        expiresAt,
      },
    },
  };
}

/** A test harness exposing `openDocument` via a button click. */
function Harness({
  options,
}: {
  client: Client;
  options?: UseDocumentViewerOptions;
}): React.JSX.Element {
  const { openDocument } = useDocumentViewer(options);
  return (
    <button type="button" onClick={() => void openDocument("doc-1")}>
      open
    </button>
  );
}

function renderHarness(client: Client, options?: UseDocumentViewerOptions): void {
  render(
    <UrqlProvider value={client}>
      <AuthSessionProvider token={makeToken()}>
        <TenantContextProvider>
          <OverlayProvider>
            <Harness client={client} options={options} />
          </OverlayProvider>
        </TenantContextProvider>
      </AuthSessionProvider>
    </UrqlProvider>,
  );
}

describe("isExpired", () => {
  it("is expired exactly at and after expiresAt (Req 11.3)", () => {
    const at = Date.parse("2026-01-01T00:00:00.000Z");
    expect(isExpired("2026-01-01T00:00:00.000Z", at)).toBe(true);
    expect(isExpired("2026-01-01T00:00:00.000Z", at + 1)).toBe(true);
  });

  it("is not expired before expiresAt (Req 11.3)", () => {
    const at = Date.parse("2026-01-01T00:00:00.000Z");
    expect(isExpired("2026-01-01T00:00:00.000Z", at - 1)).toBe(false);
  });

  it("treats an unparseable expiresAt as expired so the viewer refetches", () => {
    expect(isExpired("not-a-date", Date.now())).toBe(true);
  });
});

describe("DocumentFrame", () => {
  it("loads only through the provided authorizedUrl (Req 11.5)", () => {
    render(
      <DocumentFrame documentId="doc-1" authorizedUrl="https://sas.example/doc-1?sig=abc" />,
    );
    const frame = document.querySelector("iframe");
    expect(frame).toHaveAttribute("src", "https://sas.example/doc-1?sig=abc");
  });
});

describe("useDocumentViewer.openDocument", () => {
  it("fetches a SAS_URL and opens the document in the Slideover (Req 11.1, 11.2, 11.5)", async () => {
    const { client, calls } = makeClient([
      secureUrl("https://sas.example/doc-1?sig=abc", "2999-01-01T00:00:00.000Z"),
    ]);
    renderHarness(client, { now: () => 0 });

    screen.getByRole("button", { name: "open" }).click();

    await waitFor(() => {
      const frame = document.querySelector('[data-document-viewer="frame"] iframe');
      expect(frame).toHaveAttribute("src", "https://sas.example/doc-1?sig=abc");
    });
    // A single fetch primes the cache; the URL comes from getPrivateDocumentUrl.
    expect(calls()).toBe(1);
  });

  it("refetches a fresh SAS_URL once the cached one has expired (Req 11.3)", async () => {
    let now = 0;
    const { client, calls } = makeClient([
      secureUrl("https://sas.example/first?sig=1", "1970-01-01T00:00:10.000Z"),
      secureUrl("https://sas.example/second?sig=2", "2999-01-01T00:00:00.000Z"),
    ]);
    renderHarness(client, { now: () => now });

    const button = screen.getByRole("button", { name: "open" });

    // First open: expires at t=10000ms; open at t=0 loads the first URL.
    button.click();
    await waitFor(() =>
      expect(
        document.querySelector('[data-document-viewer="frame"] iframe'),
      ).toHaveAttribute("src", "https://sas.example/first?sig=1"),
    );
    expect(calls()).toBe(1);

    // Advance past expiry: the next open must refetch before loading.
    now = 20000;
    button.click();
    await waitFor(() =>
      expect(
        document.querySelector('[data-document-viewer="frame"] iframe'),
      ).toHaveAttribute("src", "https://sas.example/second?sig=2"),
    );
    expect(calls()).toBe(2);
  });

  it("shows access-denied and never loads on an Authorization_Error (Req 11.4)", async () => {
    const { client } = makeClient([
      { error: { graphQLErrors: [{ extensions: { code: "FORBIDDEN" } }], message: "denied" } },
    ]);
    renderHarness(client, { now: () => 0 });

    screen.getByRole("button", { name: "open" }).click();

    await waitFor(() =>
      expect(
        document.querySelector('[data-document-viewer="access-denied"]'),
      ).toBeInTheDocument(),
    );
    // The document frame is never rendered.
    expect(
      document.querySelector('[data-document-viewer="frame"]'),
    ).not.toBeInTheDocument();
  });
});
