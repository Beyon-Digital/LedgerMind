import { render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DashboardLayout } from "@/components/dashboard-layout";

import { DashboardProviders } from "./providers";

/**
 * SMOKE test for the dashboard shell wiring (task 16.1).
 *
 * Confirms the integration step composes the full provider stack around the
 * reused `DashboardLayout` and leaves no view orphaned:
 *   - `DashboardProviders` (AuthSession → TenantContext → GraphQL → Overlay →
 *     CommandPalette) mounts around the shell without crashing.
 *   - Every real dashboard route (Ledger / Accounts / Reconciliation /
 *     Documents / Messages) is reachable from the `Sidebar` via `next/link`
 *     anchors, i.e. client-side navigation with no full page reload (Req 15.3).
 *   - The `Context_Switcher` is mounted top-left of the sidebar and populated
 *     with one entry per `Tenant_Mapping` from the injected session (Req 5.1).
 *   - The active route is highlighted with the `accent` color, reserving accent
 *     for active states (Req 15.4).
 *
 * The broader visual-fidelity EXAMPLE coverage (fonts, tokens, 240px shell,
 * semantic-color restriction) lives in task 16.2.
 */

const push = vi.fn();
const prefetch = vi.fn();

// The palette (mounted by DashboardProviders) reads useRouter; the Sidebar reads
// usePathname to highlight the active route.
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push, prefetch }),
  usePathname: () => "/ledger",
}));

/** Build a decodable (unsigned) JWT carrying the given claims payload. */
function makeToken(payload: Record<string, unknown>): string {
  const body = Buffer.from(JSON.stringify(payload)).toString("base64url");
  return `header.${body}.signature`;
}

const TOKEN = makeToken({
  active_tenant_context: "tenant-a",
  tenant_mappings: [
    { tenant_id: "tenant-a", schema_name: "Acme", scopes: ["ledger:read", "ledger:write"] },
    { tenant_id: "tenant-b", schema_name: "Globex", scopes: ["ledger:read"] },
  ],
});

beforeEach(() => {
  push.mockClear();
  prefetch.mockClear();
  window.localStorage.setItem("finops.authToken", TOKEN);
});

afterEach(() => {
  window.localStorage.clear();
});

function renderShell(): void {
  render(
    <DashboardProviders>
      <DashboardLayout>
        <div data-testid="page-body">Ledger page body</div>
      </DashboardLayout>
    </DashboardProviders>,
  );
}

describe("DashboardProviders mounts the shell (task 16.1)", () => {
  it("renders the reused 240px shell with the page body in the main region", () => {
    renderShell();

    const aside = document.querySelector("aside");
    const main = document.querySelector("main");
    expect(aside).toHaveClass("w-60");
    expect(main).toHaveClass("ml-60");

    const body = screen.getByTestId("page-body");
    expect(main?.contains(body)).toBe(true);
    expect(aside?.contains(body)).toBe(false);
  });

  it("exposes every dashboard route as a client-side link (Req 15.3)", () => {
    renderShell();
    const nav = document.querySelector("nav");
    expect(nav).not.toBeNull();
    const scoped = within(nav as HTMLElement);

    const expected: Array<[string, string]> = [
      ["Ledger", "/ledger"],
      ["Accounts", "/accounts"],
      ["Reconciliation", "/reconciliation"],
      ["Documents", "/documents"],
      ["Messages", "/messages"],
    ];

    for (const [label, href] of expected) {
      const link = scoped.getByRole("link", { name: label });
      expect(link).toHaveAttribute("href", href);
    }
  });

  it("highlights the active route with the accent color (Req 15.4)", () => {
    renderShell();
    const nav = document.querySelector("nav") as HTMLElement;
    const active = within(nav).getByRole("link", { name: "Ledger" });
    expect(active).toHaveAttribute("aria-current", "page");
    expect(active.className).toContain("text-accent");

    // A non-active link is not accent-colored.
    const inactive = within(nav).getByRole("link", { name: "Accounts" });
    expect(inactive).not.toHaveAttribute("aria-current");
    expect(inactive.className).not.toContain("text-accent");
  });
});

describe("Context_Switcher is mounted top-left and populated (Req 5.1)", () => {
  it("renders one option per Tenant_Mapping from the injected session", () => {
    renderShell();

    const select = screen.getByLabelText("Active tenant context") as HTMLSelectElement;
    const aside = document.querySelector("aside");
    // Mounted inside the sidebar rail.
    expect(aside?.contains(select)).toBe(true);

    const optionLabels = Array.from(select.options).map((o) => o.textContent);
    expect(optionLabels).toEqual(["Acme", "Globex"]);
    // The active tenant from the JWT is the initial selection.
    expect(select.value).toBe("tenant-a");
  });
});
