import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import { Checkbox } from "./checkbox";
import { Label } from "./field";

describe("Checkbox", () => {
  it("holds its own state from defaultChecked and toggles with Space", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<Checkbox aria-label="Include tax" defaultChecked={false} onCheckedChange={onChange} />);
    const box = screen.getByRole("checkbox", { name: "Include tax" });
    expect(box).toHaveAttribute("aria-checked", "false");
    await user.tab();
    expect(box).toHaveFocus();
    await user.keyboard(" ");
    expect(box).toHaveAttribute("aria-checked", "true");
    expect(onChange).toHaveBeenLastCalledWith(true);
    await user.keyboard(" ");
    expect(box).toHaveAttribute("aria-checked", "false");
    expect(onChange).toHaveBeenLastCalledWith(false);
  });

  it("shows only what the caller holds when controlled", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const { rerender } = render(
      <Checkbox aria-label="Include tax" checked={false} onCheckedChange={onChange} />,
    );
    const box = screen.getByRole("checkbox");
    await user.click(box);
    expect(onChange).toHaveBeenCalledWith(true);
    // The caller did not take the change, so the box did not move.
    expect(box).toHaveAttribute("aria-checked", "false");
    rerender(<Checkbox aria-label="Include tax" checked onCheckedChange={onChange} />);
    expect(box).toHaveAttribute("aria-checked", "true");
  });

  it("reports a partly chosen list as mixed and becomes checked on the next press", async () => {
    const user = userEvent.setup();
    function Example() {
      const [checked, setChecked] = useState<boolean | "indeterminate">("indeterminate");
      return (
        <Checkbox aria-label="Select all rows" checked={checked} onCheckedChange={setChecked} />
      );
    }
    render(<Example />);
    const box = screen.getByRole("checkbox", { name: "Select all rows" });
    expect(box).toHaveAttribute("aria-checked", "mixed");
    expect(box).toHaveAttribute("data-state", "indeterminate");
    await user.click(box);
    expect(box).toHaveAttribute("aria-checked", "true");
  });

  it("is named by a label, and the label toggles it", async () => {
    const user = userEvent.setup();
    render(
      <>
        <Checkbox id="remember" />
        <Label htmlFor="remember">Remember this device</Label>
      </>,
    );
    const box = screen.getByRole("checkbox", { name: "Remember this device" });
    await user.click(screen.getByText("Remember this device"));
    expect(box).toBeChecked();
  });

  it("does nothing when disabled", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<Checkbox aria-label="Include tax" disabled onCheckedChange={onChange} />);
    const box = screen.getByRole("checkbox");
    expect(box).toBeDisabled();
    await user.click(box);
    expect(onChange).not.toHaveBeenCalled();
    expect(box).toHaveAttribute("aria-checked", "false");
  });

  it("carries the slot the focus ring is keyed on and a target as tall as a control", () => {
    render(<Checkbox aria-label="Include tax" />);
    const box = screen.getByRole("checkbox");
    expect(box).toHaveAttribute("data-slot", "checkbox");
    expect(box.className).toContain("size-10");
    expect(box.className).toContain("pointer-coarse:size-11");
  });
});
