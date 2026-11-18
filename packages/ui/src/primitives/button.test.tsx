import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { Button } from "./button";

describe("Button (shared specification)", () => {
  it("renders a type=button control with the secondary 40px style by default", () => {
    render(<Button>Save</Button>);
    const button = screen.getByRole("button", { name: "Save" });
    expect(button).toHaveAttribute("type", "button");
    expect(button).toHaveAttribute("data-slot", "button");
    expect(button.className).toContain("h-10");
    expect(button.className).toContain("border-border-strong");
  });

  it("uses the accent fill for the primary variant", () => {
    render(<Button variant="primary">Create invoice</Button>);
    expect(screen.getByRole("button").className).toContain("bg-accent");
  });

  it("calls onClick, and does not when disabled", () => {
    const onClick = vi.fn();
    const { rerender } = render(<Button onClick={onClick}>Go</Button>);
    fireEvent.click(screen.getByRole("button"));
    expect(onClick).toHaveBeenCalledTimes(1);
    rerender(
      <Button onClick={onClick} disabled>
        Go
      </Button>,
    );
    fireEvent.click(screen.getByRole("button"));
    expect(onClick).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button")).toBeDisabled();
  });

  it("styles a link through asChild without adding a button type", () => {
    render(
      <Button asChild variant="secondary">
        <a href="/app/money">Open money</a>
      </Button>,
    );
    const link = screen.getByRole("link", { name: "Open money" });
    expect(link).toHaveAttribute("data-slot", "button");
    expect(link).not.toHaveAttribute("type");
  });

  it("merges a caller class over the variant class", () => {
    render(<Button className="h-8">Compact</Button>);
    const classes = screen.getByRole("button").className.split(" ");
    expect(classes).toContain("h-8");
    expect(classes).not.toContain("h-10");
  });
});
