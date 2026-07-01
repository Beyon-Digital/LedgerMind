import type { Metadata } from "next";

/**
 * Public marketing route-group layout (Component 15: Marketing_Site).
 *
 * Frames the anonymous Marketing_Site (ui-spec §4). Unlike the `(dashboard)`
 * route group, this group mounts NO provider stack, holds NO Auth_Session
 * token, and makes NO API calls — it is served to anonymous users on the
 * public internet (Requirement 16.4). It inherits only the root
 * `app/layout.tsx` (fonts + globals) and adds the dark-mode header that opens
 * the high-contrast hero (Requirement 16.1).
 *
 * This is a plain Server Component: it ships zero client JavaScript, which is
 * what keeps the public surface free of any authenticated state.
 */

export const metadata: Metadata = {
  title: "LedgerMind — Unified FinOps Engine",
  description:
    "OCR capture, AI reconciliation routing, and a real-time Chat Bridge over an exact-decimal GraphQL API.",
};

export default function MarketingLayout({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <div className="min-h-screen bg-[#0A0B14] text-white">
      {/* Dark-mode header — the top of the high-contrast hero (Req 16.1). */}
      <header
        data-testid="marketing-header"
        className="sticky top-0 z-20 border-b border-white/10 bg-[#0A0B14]/80 backdrop-blur"
      >
        <nav className="mx-auto flex h-16 max-w-6xl items-center justify-between px-6">
          <a
            href="/"
            className="flex items-center gap-2 font-semibold tracking-tight"
          >
            <span
              aria-hidden
              className="inline-block h-2.5 w-2.5 rounded-full bg-accent animate-mkt-pulse"
            />
            LedgerMind
          </a>
          <div className="flex items-center gap-6 text-sm text-white/70">
            <a href="#capabilities" className="hover:text-white">
              Capabilities
            </a>
            <a href="#developers" className="hover:text-white">
              Developers
            </a>
            <a
              href="/ledger"
              className="rounded-md bg-accent px-3 py-1.5 font-medium text-white hover:opacity-90"
            >
              Open App
            </a>
          </div>
        </nav>
      </header>
      {children}
    </div>
  );
}
