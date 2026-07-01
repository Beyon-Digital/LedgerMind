/**
 * Marketing_Site landing page (Component 15, ui-spec §4).
 *
 * The public, anonymous entry point served at `/`. It is a pure Server
 * Component — no `"use client"`, no provider stack, no Auth_Session token, and
 * no GraphQL/API calls — so it is reachable by anonymous users on the public
 * internet with no authenticated state (Requirement 16.4). Every moving part
 * is a declarative CSS animation (see globals.css `mkt-*` keyframes), so the
 * bento grid "simulates the UI working" without shipping client JavaScript.
 *
 * Sections:
 *   1. High-contrast hero — dark header (in layout.tsx) → mesh-gradient
 *      background, large track-tight typography (Req 16.1).
 *   2. Interactive bento grid — OCR scan, AI routing, Chat Bridge (Req 16.2).
 *   3. Dark-mode GraphQL code-snippet block (Req 16.3).
 */

// The GraphQL snippet is rendered as inert text (never executed) so the public
// page demonstrates the developer experience without making an API call.
const GRAPHQL_SNIPPET = `import { createClient, fetchExchange } from "urql";

const client = createClient({
  url: "https://api.ledgermind.dev/graphql",
  exchanges: [fetchExchange],
  fetchOptions: () => ({
    headers: { Authorization: \`Bearer \${session.token}\` },
  }),
});

const LEDGER = \`
  query Ledger($accountNumber: String!) {
    ledger(accountNumber: $accountNumber) {
      totalCount
      entries { id postedAt description debits credits }
    }
  }
\`;

const { data } = await client
  .query(LEDGER, { accountNumber: "1000" })
  .toPromise();`;

export default function MarketingPage(): React.JSX.Element {
  return (
    <main className="bg-[#0A0B14] text-white">
      {/* ── 1. Hero ─────────────────────────────────────────────── */}
      <section
        data-testid="marketing-hero"
        className="relative overflow-hidden"
      >
        {/* Mesh-gradient background (Req 16.1). Layered radial gradients in the
            accent blurple + violet over the near-black hero. */}
        <div
          aria-hidden
          className="pointer-events-none absolute inset-0"
          style={{
            backgroundImage:
              "radial-gradient(60% 60% at 20% 10%, rgba(99,91,255,0.35) 0%, transparent 60%), radial-gradient(50% 50% at 85% 20%, rgba(139,92,246,0.28) 0%, transparent 55%), radial-gradient(45% 45% at 60% 90%, rgba(56,189,248,0.18) 0%, transparent 60%)",
          }}
        />
        <div className="relative mx-auto max-w-6xl px-6 py-28 text-center sm:py-36">
          <span className="inline-flex items-center gap-2 rounded-full border border-white/15 bg-white/5 px-3 py-1 text-xs font-medium text-white/70">
            <span
              aria-hidden
              className="h-1.5 w-1.5 rounded-full bg-ok animate-mkt-pulse"
            />
            Multi-tenant FinOps, reconciled in real time
          </span>
          <h1 className="mx-auto mt-8 max-w-4xl text-5xl font-semibold tracking-tighter sm:text-7xl">
            The unified engine for
            <span className="block bg-gradient-to-r from-accent to-[#8B5CF6] bg-clip-text text-transparent">
              exact-decimal finance
            </span>
          </h1>
          <p className="mx-auto mt-6 max-w-2xl text-lg leading-relaxed text-white/70">
            Capture documents with OCR, route reconciliation with AI, and
            collaborate over a real-time Chat Bridge — all on one exact-decimal
            GraphQL API.
          </p>
          <div className="mt-10 flex items-center justify-center gap-4">
            <a
              href="/ledger"
              className="rounded-md bg-accent px-5 py-2.5 font-medium text-white hover:opacity-90"
            >
              Open the App
            </a>
            <a
              href="#developers"
              className="rounded-md border border-white/15 px-5 py-2.5 font-medium text-white/80 hover:bg-white/5"
            >
              View the API
            </a>
          </div>
        </div>
      </section>

      {/* ── 2. Interactive bento grid ───────────────────────────── */}
      <section
        id="capabilities"
        data-testid="bento-grid"
        className="mx-auto grid max-w-6xl grid-cols-1 gap-4 px-6 pb-8 md:grid-cols-3 md:grid-rows-2"
      >
        {/* OCR — a scan line sweeps a receipt (spans two rows). */}
        <article
          data-testid="bento-ocr"
          className="relative overflow-hidden rounded-2xl border border-white/10 bg-white/[0.03] p-6 md:row-span-2"
        >
          <h3 className="text-sm font-semibold uppercase tracking-wide text-white/60">
            OCR Capture
          </h3>
          <p className="mt-2 text-lg font-medium tracking-tight">
            Receipts become structured entries.
          </p>
          {/* Simulated receipt with a sweeping scan line. */}
          <div className="relative mt-6 overflow-hidden rounded-lg border border-white/10 bg-[#11131f] p-4">
            <div className="space-y-2">
              {["INVOICE #4821", "Subtotal", "Tax", "Total 1,234.56"].map(
                (line) => (
                  <div
                    key={line}
                    className="h-2.5 rounded bg-white/10"
                    style={{
                      width: `${40 + (line.length % 5) * 12}%`,
                    }}
                  />
                ),
              )}
            </div>
            <div
              aria-hidden
              className="animate-mkt-scan absolute inset-x-0 top-0 h-8 bg-gradient-to-b from-accent/50 to-transparent"
            />
          </div>
        </article>

        {/* AI routing — a JSON block populates line by line. */}
        <article
          data-testid="bento-ai-routing"
          className="relative overflow-hidden rounded-2xl border border-white/10 bg-white/[0.03] p-6 md:col-span-2"
        >
          <h3 className="text-sm font-semibold uppercase tracking-wide text-white/60">
            AI Reconciliation Routing
          </h3>
          <p className="mt-2 text-lg font-medium tracking-tight">
            Matches route themselves to the right ledger.
          </p>
          <pre className="mt-4 overflow-x-auto rounded-lg border border-white/10 bg-[#11131f] p-4 font-mono text-xs text-white/80">
            {[
              "{",
              '  "match": "auto",',
              '  "confidence": 0.985,',
              '  "route": "ledger:write",',
              '  "reconciledAt": "2024-06-01T12:00:00Z"',
              "}",
            ].map((line, i) => (
              <div
                key={line}
                className="animate-mkt-populate"
                style={{ animationDelay: `${i * 0.18}s` }}
              >
                {line}
              </div>
            ))}
          </pre>
        </article>

        {/* Chat Bridge — an incoming message arrives in a thread. */}
        <article
          data-testid="bento-chat-bridge"
          className="relative overflow-hidden rounded-2xl border border-white/10 bg-white/[0.03] p-6 md:col-span-2"
        >
          <h3 className="text-sm font-semibold uppercase tracking-wide text-white/60">
            Chat Bridge
          </h3>
          <p className="mt-2 text-lg font-medium tracking-tight">
            Talk to entries in real time.
          </p>
          <div className="mt-4 space-y-2">
            <div className="max-w-[70%] rounded-2xl rounded-tl-sm bg-white/10 px-3 py-2 text-sm">
              Can you flag invoice #4821 for review?
            </div>
            <div
              className="animate-mkt-arrive ml-auto max-w-[70%] rounded-2xl rounded-tr-sm bg-accent px-3 py-2 text-sm"
              style={{ animationDelay: "0.5s" }}
            >
              Flagged and routed to approvals ✓
            </div>
          </div>
        </article>
      </section>

      {/* ── 3. Dark-mode GraphQL code-snippet block ─────────────── */}
      <section
        id="developers"
        className="mx-auto max-w-6xl px-6 pb-28 pt-8"
      >
        <div className="grid grid-cols-1 items-center gap-8 md:grid-cols-2">
          <div>
            <h2 className="text-3xl font-semibold tracking-tight sm:text-4xl">
              Code-first by design
            </h2>
            <p className="mt-4 text-white/70">
              Connect in minutes with a typed GraphQL client. Every monetary
              field is an exact-decimal string — no binary float, no rounding
              surprises.
            </p>
          </div>
          {/* The snippet is inert text demonstrating the developer experience —
              it is never executed and makes no request from this page. */}
          <div
            data-testid="code-snippet"
            className="overflow-hidden rounded-xl border border-white/10 bg-[#0d0f1a] shadow-pop"
          >
            <div className="flex items-center gap-2 border-b border-white/10 px-4 py-3">
              <span className="h-3 w-3 rounded-full bg-danger/70" />
              <span className="h-3 w-3 rounded-full bg-warn/70" />
              <span className="h-3 w-3 rounded-full bg-ok/70" />
              <span className="ml-2 font-mono text-xs text-white/50">
                ledger-client.ts
              </span>
            </div>
            <pre className="overflow-x-auto p-4 font-mono text-xs leading-relaxed text-white/85">
              <code>{GRAPHQL_SNIPPET}</code>
            </pre>
          </div>
        </div>
      </section>
    </main>
  );
}
