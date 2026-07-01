import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { Button } from "./button";

/**
 * Unit tests for the Shadcn-derived {@link Button} primitive.
 *
 * Confirms the primitive renders and is resolvable/usable from the package
 * (Requirement 10.1) and that its variant styling and ref forwarding behave.
 */
describe("Button", () => {
  it("renders the Shadcn primitive with its children", () => {
    render(<Button>Save entry</Button>);

    const button = screen.getByRole("button", { name: "Save entry" });
    expect(button).toBeInTheDocument();
  });

  it("defaults to type=button and the default variant classes", () => {
    render(<Button>Default</Button>);

    const button = screen.getByRole("button", { name: "Default" });
    expect(button).toHaveAttribute("type", "button");
    expect(button).toHaveClass("bg-accent");
  });

  it("applies variant and merges custom className", () => {
    render(
      <Button variant="outline" className="custom-class">
        Outlined
      </Button>,
    );

    const button = screen.getByRole("button", { name: "Outlined" });
    expect(button).toHaveClass("border");
    expect(button).toHaveClass("custom-class");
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
