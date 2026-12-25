import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Label } from "./field";
import { Switch } from "./switch";

describe("Switch", () => {
  it("holds its own state from defaultChecked and toggles with Space and Enter", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<Switch aria-label="Email reminders" defaultChecked onCheckedChange={onChange} />);
    const control = screen.getByRole("switch", { name: "Email reminders" });
    expect(control).toHaveAttribute("aria-checked", "true");
    await user.tab();
    expect(control).toHaveFocus();
    await user.keyboard(" ");
    expect(control).toHaveAttribute("aria-checked", "false");
    expect(onChange).toHaveBeenLastCalledWith(false);
    await user.keyboard("{Enter}");
    expect(control).toHaveAttribute("aria-checked", "true");
    expect(onChange).toHaveBeenLastCalledWith(true);
  });

  it("shows only what the caller holds when controlled", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const { rerender } = render(
      <Switch aria-label="Email reminders" checked={false} onCheckedChange={onChange} />,
    );
    const control = screen.getByRole("switch");
    await user.click(control);
    expect(onChange).toHaveBeenCalledWith(true);
    expect(control).toHaveAttribute("aria-checked", "false");
    rerender(<Switch aria-label="Email reminders" checked onCheckedChange={onChange} />);
    expect(control).toHaveAttribute("aria-checked", "true");
  });

  it("is named by a label, and the label toggles it", async () => {
    const user = userEvent.setup();
    render(
      <>
        <Label htmlFor="reminders">Email reminders</Label>
        <Switch id="reminders" />
      </>,
    );
    await user.click(screen.getByText("Email reminders"));
    expect(screen.getByRole("switch", { name: "Email reminders" })).toBeChecked();
  });

  it("does nothing when disabled", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<Switch aria-label="Email reminders" disabled onCheckedChange={onChange} />);
    const control = screen.getByRole("switch");
    expect(control).toBeDisabled();
    await user.click(control);
    expect(onChange).not.toHaveBeenCalled();
    expect(control).toHaveAttribute("aria-checked", "false");
  });

  it("marks the state by the thumb's side, moved on the shared lively spring", async () => {
    const user = userEvent.setup();
    const { container } = render(<Switch aria-label="Email reminders" />);
    const control = screen.getByRole("switch");
    expect(control).toHaveAttribute("data-slot", "switch");
    expect(control.className).toContain("h-10");
    const thumb = container.querySelector('[data-slot="switch-thumb"]')!;
    expect(thumb).toHaveAttribute("data-state", "unchecked");
    expect(thumb.className).toContain("motion-switch-thumb");
    expect(thumb.className).toContain("data-[state=checked]:translate-x-5");
    await user.click(control);
    expect(thumb).toHaveAttribute("data-state", "checked");
  });
});
