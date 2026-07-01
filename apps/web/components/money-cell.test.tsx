import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { asMonetary } from "../lib/money/decimal";
import { MoneyCell } from "./money-cell";

/**
 * Tests for the reusable MoneyCell.
 *
 * Covers right-aligned `font-mono tabular-nums` rendering of a valid
 * MonetaryString (Requirements 2.2, 15.2) and the non-blocking error indicator
 * for an invalid value, with no numeric approximation substituted
 * (Requirement 2.5).
 */
describe("MoneyCell valid rendering", () => {
  it("renders a valid MonetaryString grouped and fixed-scale", () => {
    const { container } = render(<MoneyCell value={asMonetary("1200")} />);
    const cell = container.firstElementChild as HTMLElement;

    expect(cell).toHaveTextContent("1,200.0000");
    expect(cell).toHaveClass("text-right");
    expect(cell).toHaveClass("font-mono");
    expect(cell).toHaveClass("tabular-nums");
    expect(cell).not.toHaveAttribute("data-invalid");
  });

  it("renders a negative value with its sign preserved", () => {
    const { container } = render(<MoneyCell value={asMonetary("-3450.75")} />);
    const cell = container.firstElementChild as HTMLElement;

    expect(cell).toHaveTextContent("-3,450.7500");
    expect(cell).toHaveClass("tabular-nums");
  });

  it("accepts a raw decimal string value", () => {
    const { container } = render(<MoneyCell value="0.5" />);
    const cell = container.firstElementChild as HTMLElement;

    expect(cell).toHaveTextContent("0.5000");
  });
});

describe("MoneyCell invalid value handling", () => {
  it("renders a non-blocking error indicator for an invalid value", () => {
    const { container } = render(<MoneyCell value="not-a-number" />);
    const cell = container.firstElementChild as HTMLElement;

    expect(cell).toHaveAttribute("data-invalid", "true");
    expect(cell).toHaveAttribute("title", "Invalid monetary value");
    // Keeps the alignment classes so the column stays visually consistent.
    expect(cell).toHaveClass("text-right");
    expect(cell).toHaveClass("tabular-nums");
  });

  it("does not substitute a numeric approximation for an invalid value", () => {
    const { container } = render(<MoneyCell value="12.3.4" />);
    const cell = container.firstElementChild as HTMLElement;

    // No digits from a coerced number leak through — only the marker glyph.
    expect(cell.textContent).not.toMatch(/\d/);
    expect(cell).toHaveAttribute("data-invalid", "true");
  });

  it("treats an empty string as invalid", () => {
    const { container } = render(<MoneyCell value="" />);
    const cell = container.firstElementChild as HTMLElement;

    expect(cell).toHaveAttribute("data-invalid", "true");
  });

  it("exposes an accessible label for an invalid value", () => {
    const { container } = render(
      <MoneyCell value="bad" aria-label="Debits" />,
    );
    const cell = container.firstElementChild as HTMLElement;

    expect(cell).toHaveAttribute("aria-label", "Debits: invalid amount");
  });
});
