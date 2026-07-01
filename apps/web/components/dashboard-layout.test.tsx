import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { DashboardLayout } from "./dashboard-layout";
import { Sidebar } from "./sidebar";

/**
 * Tests for the Dashboard_Layout shell.
 *
 * Covers the sidebar's constant 240px width (Requirements 3.1, 3.3) and that
 * child content is routed exclusively into the main content region, never into
 * the sidebar or top navigation (Requirement 3.2).
 */
describe("Sidebar width constancy", () => {
  it("renders the sidebar at a constant 240px (w-60) width", () => {
    const { container } = render(<Sidebar />);
    const aside = container.querySelector("aside");

    expect(aside).not.toBeNull();
    // w-60 is Tailwind's 240px width token (60 * 4px).
    expect(aside).toHaveClass("w-60");
  });

  it("keeps the sidebar at 240px regardless of the main content rendered", () => {
    const { container: narrow } = render(
      <DashboardLayout>
        <span>tiny</span>
      </DashboardLayout>,
    );
    const narrowAside = narrow.querySelector("aside");
    expect(narrowAside).toHaveClass("w-60");

    const { container: wide } = render(
      <DashboardLayout>
        <div style={{ width: 5000 }}>
          {"x".repeat(2000)}
          <p>a lot of very wide content that fills the main region</p>
        </div>
      </DashboardLayout>,
    );
    const wideAside = wide.querySelector("aside");
    // Same width token applied — width does not vary with main-region content.
    expect(wideAside).toHaveClass("w-60");
    expect(wideAside?.className).toEqual(narrowAside?.className);
  });

  it("still renders the sidebar at 240px when there is no child content", () => {
    const { container } = render(<DashboardLayout />);
    const aside = container.querySelector("aside");

    expect(aside).not.toBeNull();
    expect(aside).toHaveClass("w-60");
  });
});

describe("Child content routing into the main content region", () => {
  it("renders children inside <main> and not inside the sidebar or top nav", () => {
    const { container } = render(
      <DashboardLayout>
        <div data-testid="page-content">Ledger page body</div>
      </DashboardLayout>,
    );

    const main = container.querySelector("main");
    const aside = container.querySelector("aside");
    const header = container.querySelector("header");
    const content = screen.getByTestId("page-content");

    expect(main).not.toBeNull();
    expect(main).toContainElement(content);
    // The content must NOT live inside the sidebar or the top navigation.
    expect(aside?.contains(content)).toBe(false);
    expect(header?.contains(content)).toBe(false);
  });

  it("offsets the main region by the sidebar width (ml-60)", () => {
    const { container } = render(
      <DashboardLayout>
        <span>body</span>
      </DashboardLayout>,
    );
    const main = container.querySelector("main");

    // ml-60 == 240px left margin, so the main region width resolves to the
    // viewport width minus the fixed 240px sidebar (Requirement 3.1/3.4).
    expect(main).toHaveClass("ml-60");
  });
});
