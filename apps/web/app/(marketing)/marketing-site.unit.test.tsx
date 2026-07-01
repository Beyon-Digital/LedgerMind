import { readFileSync } from "node:fs";
import { join } from "node:path";

import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import MarketingLayout from "./layout";
import MarketingPage from "./page";

/**
 * Unit test for the Marketing_Site (Component 15, ui-spec §4, task 15.1).
 *
 * Verifies the three required surfaces render — the high-contrast hero
 * (Req 16.1), the interactive bento grid showcasing OCR / AI routing / Chat
 * Bridge (Req 16.2), and the dark-mode GraphQL code-snippet block (Req 16.3) —
 * and that the public route is a plain anonymous surface: no `"use client"`
 * directive and no imports of the provider stack, Auth_Session token, or
 * GraphQL/API client (Req 16.4).
 *
 * The broader EXAMPLE coverage lives in task 15.2 and is intentionally not
 * duplicated here.
 */

const MARKETING_DIR = join(process.cwd(), "app", "(marketing)");

function renderMarketing() {
  return render(
    <MarketingLayout>
      <MarketingPage />
    </MarketingLayout>,
  );
}

describe("Marketing_Site renders the required surfaces", () => {
  it("renders the high-contrast hero (Req 16.1)", () => {
    const { getByTestId } = renderMarketing();
    const hero = getByTestId("marketing-hero");
    expect(hero).toBeInTheDocument();
    // Large, track-tight headline per ui-spec §4.
    const heading = hero.querySelector("h1");
    expect(heading).not.toBeNull();
    expect(heading?.className).toMatch(/tracking-tighter/);
    expect(heading?.className).toMatch(/text-(5xl|7xl)/);
  });

  it("renders the bento grid for OCR, AI routing, and Chat Bridge (Req 16.2)", () => {
    const { getByTestId } = renderMarketing();
    expect(getByTestId("bento-grid")).toBeInTheDocument();
    expect(getByTestId("bento-ocr")).toBeInTheDocument();
    expect(getByTestId("bento-ai-routing")).toBeInTheDocument();
    expect(getByTestId("bento-chat-bridge")).toBeInTheDocument();
  });

  it("drives the bento grid with CSS animations, not client JS (Req 16.2)", () => {
    const { getByTestId } = renderMarketing();
    // The OCR card carries the scan-line animation utility.
    expect(
      getByTestId("bento-ocr").querySelector(".animate-mkt-scan"),
    ).not.toBeNull();
    // The AI-routing JSON block populates line by line.
    expect(
      getByTestId("bento-ai-routing").querySelector(".animate-mkt-populate"),
    ).not.toBeNull();
    // The Chat Bridge message arrives.
    expect(
      getByTestId("bento-chat-bridge").querySelector(".animate-mkt-arrive"),
    ).not.toBeNull();
  });

  it("renders a dark-mode GraphQL code-snippet block (Req 16.3)", () => {
    const { getByTestId } = renderMarketing();
    const snippet = getByTestId("code-snippet");
    expect(snippet).toBeInTheDocument();
    // Demonstrates connecting to the GraphQL API.
    expect(snippet.textContent).toMatch(/graphql/i);
    expect(snippet.querySelector("pre")).not.toBeNull();
  });
});

describe("Marketing_Site is an anonymous public surface (Req 16.4)", () => {
  // Strip the inert GraphQL demo string constant so its illustrative text
  // (which contains `import ... from "urql"`, `createClient(...)`, a bearer
  // token, and an API URL) is never mistaken for real usage by the source
  // scans below.
  const sources = ["layout.tsx", "page.tsx"].map((file) => {
    const raw = readFileSync(join(MARKETING_DIR, file), "utf8");
    return {
      file,
      text: raw.replace(/const GRAPHQL_SNIPPET[\s\S]*?\.toPromise\(\);/, ""),
    };
  });

  it("ships no client-component directive (stays a Server Component)", () => {
    for (const { file, text } of sources) {
      // A real directive is a standalone statement (e.g. `"use client";` as the
      // first line), not the phrase appearing inside a doc comment.
      expect(text, `${file} should not opt into a client component`).not.toMatch(
        /^\s*["']use client["'];?\s*$/m,
      );
    }
  });

  it("imports no provider stack, Auth_Session token, or GraphQL/API client", () => {
    // Only inspect actual `import ... from "..."` specifiers.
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
      "tenant-context",
      "graphql-client",
    ];

    for (const spec of importSpecifiers) {
      for (const forbidden of FORBIDDEN) {
        expect(
          spec.includes(forbidden),
          `marketing route must not import "${spec}"`,
        ).toBe(false);
      }
    }
  });

  it("makes no network/API call from the module (no fetch/createClient/useQuery)", () => {
    for (const { file, text } of sources) {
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
