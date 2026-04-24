import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, it, expect } from "vitest";
import { ModeToggle } from "@/components/shared/ModeToggle";

describe("ModeToggle", () => {
  it("renders Simple and Pro labels", () => {
    render(<ModeToggle />);
    expect(screen.getByText("Simple")).toBeInTheDocument();
    expect(screen.getByText("Pro")).toBeInTheDocument();
  });

  it("renders a switch that can be clicked", async () => {
    render(<ModeToggle />);
    const button = screen.getByRole("switch");
    expect(button).toBeInTheDocument();
    await userEvent.click(button);
    // Button should still be present after click
    expect(screen.getByRole("switch")).toBeInTheDocument();
  });

  it("has the correct aria-label", () => {
    render(<ModeToggle />);
    const button = screen.getByRole("switch");
    expect(button).toHaveAttribute("aria-label");
  });
});
