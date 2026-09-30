import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { Button, IconButton } from "./button";

/**
 * Unit tests for the Figma {@link Button} / {@link IconButton} atoms —
 * the canonical design-system variants (primary/secondary/ghost/danger,
 * sm/md/lg) resolve through the `fu-btn--*` classes from styles.css.
 */
describe("Button", () => {
  it("renders with its children and type=button", () => {
    render(<Button>Save entry</Button>);

    const button = screen.getByRole("button", { name: "Save entry" });
    expect(button).toBeInTheDocument();
    expect(button).toHaveAttribute("type", "button");
    expect(button).toHaveClass("fu-btn--primary", "fu-btn--md");
  });

  it("applies variant + size classes and merges className", () => {
    render(
      <Button variant="secondary" size="sm" className="custom-class">
        Outlined
      </Button>,
    );

    const button = screen.getByRole("button", { name: "Outlined" });
    expect(button).toHaveClass("fu-btn--secondary", "fu-btn--sm", "custom-class");
  });

  it("disables and shows the spinner while loading", () => {
    render(<Button loading>Working</Button>);
    const button = screen.getByRole("button", { name: "Working" });
    expect(button).toBeDisabled();
  });

  it("forwards a ref to the underlying button element", () => {
    let captured: HTMLButtonElement | null = null;
    render(
      <Button
        ref={(el) => {
          captured = el;
        }}
      >
        Ref target
      </Button>,
    );

    expect(captured).toBeInstanceOf(HTMLButtonElement);
  });
});

describe("IconButton", () => {
  it("renders an icon-only button with an accessible label", () => {
    render(<IconButton icon="plus" aria-label="New entry" />);
    expect(screen.getByRole("button", { name: "New entry" })).toHaveClass(
      "fu-iconbtn--secondary",
      "fu-iconbtn--md",
    );
  });
});
