import { readFileSync } from "node:fs";
import { join } from "node:path";

import { render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DashboardLayout } from "@/components/dashboard-layout";
import { MoneyCell } from "@/components/money-cell";
import tailwindConfig from "@/tailwind.config";

import { DashboardProviders } from "./providers";

/**
 * EXAMPLE test for UI-spec visual fidelity and navigation (task 16.2).
 *
 * Pins concrete, human-checkable examples of the ui-spec §1 visual contract so
 * the reused shell keeps looking and behaving like the Stripe-style system:
 *
 *   - 15.1 The Design_Tokens resolve through theme-aware CSS custom
 *     properties (bg / surface / ink / muted / accent / border, plus the
 *     semantic ok/danger/warn set), with the light palette values and the
 *     `prefers-color-scheme: dark` override pinned in app/globals.css — the
 *     UI auto-switches light/dark with the OS preference, no JS involved.
 *   - 15.2 UI text uses Inter and financial figures use a monospace face with
 *     `tabular-nums` (asserted on the token wiring and a rendered MoneyCell).
 *   - 15.3 The shell renders a fixed 240px sidebar (`aside.w-60`) with a fluid
 *     main area (`main.ml-60`, no fixed width) and navigates between views via
 *     `next/link` anchors — client-side, no full global page reload.
 *   - 15.4 Semantic status colors (ok/danger/warn) are restricted to status
 *     indicators, while `accent` is used for primary actions / active states.
 *
 * The broader shell-wiring SMOKE coverage (provider stack mounts, every route
 * reachable, Context_Switcher populated) lives in task 16.1's
 * `shell-wiring.smoke.test.tsx`; this file complements it and does not duplicate
 * those assertions.
 */

const push = vi.fn();
const prefetch = vi.fn();

// The Sidebar reads usePathname to highlight the active route; the palette
// (mounted by DashboardProviders) reads useRouter.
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

/** Narrow the tailwind theme extension to the token maps under test. */
const themeExtend = tailwindConfig.theme?.extend ?? {};
const tokenColors = (themeExtend.colors ?? {}) as Record<string, string>;
const fontFamilies = (themeExtend.fontFamily ?? {}) as Record<string, string[]>;

/** The stylesheet that owns the concrete light/dark token values. Resolved
 * against the workspace root — vitest's working directory for this package. */
const GLOBALS_CSS = join(process.cwd(), "app", "globals.css");

describe("Design_Tokens resolve through theme-aware CSS variables (Req 15.1)", () => {
  it("maps every semantic token to its CSS custom property", () => {
    const semantic = ["bg", "surface", "ink", "muted", "accent", "border", "ok", "danger", "warn"];
    for (const name of semantic) {
      expect(tokenColors[name]).toBe(`rgb(var(--color-${name}) / <alpha-value>)`);
    }
  });

  it("pins the light palette values and a dark override in globals.css", () => {
    const css = readFileSync(GLOBALS_CSS, "utf8");

    // Light values (ui-spec §1) — pinned verbatim as RGB triplets.
    expect(css).toContain("--color-bg: 247 249 252"); // #F7F9FC
    expect(css).toContain("--color-surface: 255 255 255"); // #FFFFFF
    expect(css).toContain("--color-ink: 26 31 54"); // #1A1F36
    expect(css).toContain("--color-muted: 79 86 107"); // #4F566B
    expect(css).toContain("--color-accent: 99 91 255"); // #635BFF
    expect(css).toContain("--color-border: 227 232 238"); // #E3E8EE

    // Auto dark theme: the same custom properties are overridden under the OS
    // preference — no JavaScript and no class toggling is involved.
    expect(css).toContain("prefers-color-scheme: dark");
    expect(css).toContain("--color-bg: 13 16 28"); // #0D101C
    expect(css).toContain("--color-surface: 22 27 46"); // #161B2E
    expect(css).toContain("--color-ink: 236 239 247"); // #ECEFF7
  });
});

describe("Typography tokens: Inter for UI text, mono + tabular-nums for figures (Req 15.2)", () => {
  it("maps the sans face to Inter and the mono face to JetBrains Mono", () => {
    expect(fontFamilies.sans?.[0]).toBe("Inter");
    expect(fontFamilies.sans).toContain("var(--font-inter)");

    expect(fontFamilies.mono?.[0]).toBe("JetBrains Mono");
    expect(fontFamilies.mono).toContain("var(--font-jetbrains-mono)");
  });

  it("renders a financial figure in a mono, tabular-nums, right-aligned cell", () => {
    render(<MoneyCell value="1200.0000" aria-label="Balance" />);
    const cell = screen.getByLabelText("Balance");

    expect(cell.className).toContain("font-mono");
    expect(cell.className).toContain("tabular-nums");
    expect(cell.className).toContain("text-right");
    // Rendered through the Decimal_Engine formatter, never a JS number.
    expect(cell.textContent).toBe("1,200.0000");
  });
});

describe("Shell: fixed 240px sidebar + fluid main, client-side navigation (Req 15.3)", () => {
  it("renders a fixed 240px sidebar and a fluid main content area", () => {
    renderShell();

    const aside = document.querySelector("aside");
    const main = document.querySelector("main");

    // Sidebar is a fixed 240px rail (w-60 === 15rem === 240px).
    expect(aside).toHaveClass("w-60");
    expect(aside).toHaveClass("fixed");

    // Main is offset by the sidebar width and is fluid: no fixed width utility,
    // so it reflows to fill the remaining viewport.
    expect(main).toHaveClass("ml-60");
    const mainClasses = Array.from(main?.classList ?? []);
    expect(mainClasses.some((c) => /^w-\d/.test(c) || /^max-w-/.test(c))).toBe(false);
  });

  it("navigates between views via next/link anchors (no full page reload)", () => {
    renderShell();
    const nav = document.querySelector("nav") as HTMLElement;
    expect(nav).not.toBeNull();

    const scoped = within(nav);
    // next/link renders anchors with an href — client-side navigation.
    for (const label of ["Ledger", "Accounts", "Reconciliation", "Documents", "Messages"]) {
      const link = scoped.getByRole("link", { name: label });
      expect(link.tagName).toBe("A");
      expect(link).toHaveAttribute("href");
    }
  });
});

describe("Color usage: accent for active states, semantic colors for indicators (Req 15.4)", () => {
  it("highlights the active nav item with the accent color, not a semantic color", () => {
    renderShell();
    const nav = document.querySelector("nav") as HTMLElement;

    const active = within(nav).getByRole("link", { name: "Ledger" });
    expect(active).toHaveAttribute("aria-current", "page");
    expect(active.className).toContain("text-accent");

    const inactive = within(nav).getByRole("link", { name: "Accounts" });
    expect(inactive).not.toHaveAttribute("aria-current");
    expect(inactive.className).not.toContain("text-accent");

    // Navigation chrome never borrows a semantic status color for state.
    for (const semantic of ["text-ok", "text-danger", "text-warn"]) {
      expect(active.className).not.toContain(semantic);
      expect(inactive.className).not.toContain(semantic);
    }
  });

  it("uses a semantic status color only on a status indicator (invalid-figure marker)", () => {
    // An invalid monetary value renders a non-blocking status indicator that
    // *is* allowed to use a semantic color (danger) — this is the sanctioned use.
    render(<MoneyCell value="not-a-decimal" aria-label="Balance" />);
    const indicator = screen.getByRole("img", { name: /invalid amount/i });
    expect(indicator.className).toContain("text-danger");
    expect(indicator).toHaveAttribute("data-invalid", "true");
    // The indicator is not styled as a primary action (no accent).
    expect(indicator.className).not.toContain("accent");
  });
});
