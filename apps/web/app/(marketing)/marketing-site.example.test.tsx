import { readFileSync } from "node:fs";
import { join } from "node:path";

import { render, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import MarketingLayout from "./layout";
import MarketingPage from "./page";

/**
 * EXAMPLE test for the Marketing_Site (Component 15, ui-spec §4, task 15.2).
 *
 * Where `marketing-site.unit.test.tsx` verifies each surface in isolation, this
 * file exercises the public route the way an anonymous visitor reaches it — the
 * `MarketingLayout` (dark-mode header) framing the full `MarketingPage` — and
 * pins the end-to-end contract with a single, concrete example:
 *
 * - The high-contrast hero renders (Requirement 16.1).
 * - The interactive bento grid showcasing OCR, AI routing, and Chat Bridge
 *   renders (Requirement 16.2).
 * - The dark-mode GraphQL code-snippet block renders (Requirement 16.3).
 * - The route mounts with NO provider stack, NO Auth_Session token, and NO API
 *   access: it renders correctly with zero context providers wrapping it, makes
 *   no network call while mounting, and its source imports none of the
 *   provider/GraphQL/token machinery (Requirement 16.4).
 */

const MARKETING_DIR = join(process.cwd(), "app", "(marketing)");

/**
 * Render exactly what the App Router composes for the public `/` route: the
 * `(marketing)` layout wrapping the landing page. Crucially, this is rendered
 * bare — with no `AuthSessionProvider`, `TenantContextProvider`, urql
 * `Provider`, `CommandPaletteProvider`, or `OverlayProvider` around it. If any
 * marketing surface reached for authenticated context, this bare render would
 * throw; that it succeeds is the anonymous-mount example (Req 16.4).
 */
function renderPublicRoute() {
  return render(
    <MarketingLayout>
      <MarketingPage />
    </MarketingLayout>,
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("EXAMPLE: the Marketing_Site public route mounts end to end (Req 16.1–16.3)", () => {
  it("renders the hero, the OCR/AI-routing/Chat-Bridge bento grid, and the dark-mode GraphQL snippet together", () => {
    const { getByTestId } = renderPublicRoute();

    // The layout contributes the dark-mode header that opens the hero (Req 16.1).
    expect(getByTestId("marketing-header")).toBeInTheDocument();

    // 16.1 — the high-contrast hero with its large, track-tight headline.
    const hero = getByTestId("marketing-hero");
    expect(hero).toBeInTheDocument();
    const heading = within(hero).getByRole("heading", { level: 1 });
    expect(heading.className).toMatch(/tracking-tighter/);
    expect(heading.className).toMatch(/text-(5xl|7xl)/);

    // 16.2 — the interactive bento grid showcases all three capabilities.
    const grid = getByTestId("bento-grid");
    expect(grid).toBeInTheDocument();
    const ocr = getByTestId("bento-ocr");
    const aiRouting = getByTestId("bento-ai-routing");
    const chatBridge = getByTestId("bento-chat-bridge");
    expect(ocr).toBeInTheDocument();
    expect(aiRouting).toBeInTheDocument();
    expect(chatBridge).toBeInTheDocument();
    expect(within(ocr).getByText(/OCR Capture/i)).toBeInTheDocument();
    expect(within(aiRouting).getByText(/AI Reconciliation Routing/i)).toBeInTheDocument();
    expect(within(chatBridge).getByText(/Chat Bridge/i)).toBeInTheDocument();
    // The grid is driven by CSS animations, not client JavaScript (Req 16.2).
    expect(ocr.querySelector(".animate-mkt-scan")).not.toBeNull();
    expect(aiRouting.querySelector(".animate-mkt-populate")).not.toBeNull();
    expect(chatBridge.querySelector(".animate-mkt-arrive")).not.toBeNull();

    // 16.3 — the dark-mode code-snippet block demonstrates the GraphQL API.
    const snippet = getByTestId("code-snippet");
    expect(snippet).toBeInTheDocument();
    expect(snippet.querySelector("pre")).not.toBeNull();
    expect(snippet.textContent).toMatch(/graphql/i);
    expect(snippet.textContent).toMatch(/query\s+Ledger/);
  });
});

describe("EXAMPLE: the route is anonymous — no provider stack, no token, no API (Req 16.4)", () => {
  it("mounts with zero context providers wrapping it and issues no network call", () => {
    // Spy on every plausible network egress. The public page is a Server
    // Component that ships no client JS, so mounting it must not touch any of
    // these — there is no Auth_Session token to attach and no API to call.
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation((() => {
        throw new Error("Marketing_Site must not make a network request");
      }) as typeof fetch);

    // Rendered bare (see renderPublicRoute) — no AuthSession / TenantContext /
    // urql / CommandPalette / Overlay provider is present. A successful render
    // proves no marketing surface depends on authenticated context (Req 16.4).
    const { getByTestId } = renderPublicRoute();
    expect(getByTestId("marketing-hero")).toBeInTheDocument();
    expect(getByTestId("code-snippet")).toBeInTheDocument();

    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("imports no provider stack, Auth_Session token, or GraphQL/API client in its source", () => {
    // Strip the inert GraphQL demo string constant so its illustrative text
    // (which references `urql`, `createClient`, a bearer token, and an API URL)
    // is never mistaken for a real dependency by the import scan.
    const sources = ["layout.tsx", "page.tsx"].map((file) => {
      const raw = readFileSync(join(MARKETING_DIR, file), "utf8");
      return {
        file,
        text: raw.replace(
          /const GRAPHQL_SNIPPET[\s\S]*?\.toPromise\(\);/,
          "",
        ),
      };
    });

    const importSpecifiers = sources.flatMap(({ text }) =>
      Array.from(
        text.matchAll(/import\s+[^;]*?from\s+["']([^"']+)["']/g),
        (m) => m[1] ?? "",
      ),
    );

    const FORBIDDEN = [
      "urql",
      "graphql",
      "decimal.js",
      "providers",
      "auth-session",
      "session",
      "tenant-context",
      "graphql-client",
      "realtime",
    ];

    for (const spec of importSpecifiers) {
      for (const forbidden of FORBIDDEN) {
        expect(
          spec.includes(forbidden),
          `marketing route must not import "${spec}"`,
        ).toBe(false);
      }
    }

    // No client-component directive and no in-module network/API call.
    for (const { file, text } of sources) {
      expect(
        text,
        `${file} should stay a Server Component (no "use client")`,
      ).not.toMatch(/^\s*["']use client["'];?\s*$/m);
      expect(text, `${file} must not call fetch`).not.toMatch(/\bfetch\s*\(/);
      expect(
        text,
        `${file} must not instantiate a GraphQL client`,
      ).not.toMatch(/\bcreateClient\s*\(/);
      expect(text, `${file} must not run a query hook`).not.toMatch(
        /\buseQuery\s*\(/,
      );
    }
  });
});
