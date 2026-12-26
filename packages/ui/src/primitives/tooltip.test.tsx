import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Button } from "./button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "./tooltip";

function PrintAction({ onClick }: { onClick?: () => void }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button variant="ghost" size="icon" aria-label="Print" onClick={onClick}>
          <svg />
        </Button>
      </TooltipTrigger>
      <TooltipContent>Print</TooltipContent>
    </Tooltip>
  );
}

describe("Tooltip", () => {
  it("shows on keyboard focus, describes the trigger, and hides on Escape", async () => {
    const user = userEvent.setup();
    render(
      <TooltipProvider>
        <PrintAction />
      </TooltipProvider>,
    );
    // The icon-only button keeps its own name; the tooltip is not its name.
    const trigger = screen.getByRole("button", { name: "Print" });
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    await user.tab();
    expect(trigger).toHaveFocus();
    const tip = await screen.findByRole("tooltip");
    expect(tip).toHaveTextContent("Print");
    expect(trigger).toHaveAttribute("aria-describedby", tip.id);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("tooltip")).not.toBeInTheDocument());
    expect(trigger).toHaveFocus();
  });

  it("shows on hover after the provider's delay", async () => {
    const user = userEvent.setup();
    render(
      <TooltipProvider delayDuration={0}>
        <PrintAction />
      </TooltipProvider>,
    );
    await user.hover(screen.getByRole("button", { name: "Print" }));
    expect(await screen.findByRole("tooltip")).toHaveTextContent("Print");
  });

  it("works without a provider above it", async () => {
    const user = userEvent.setup();
    render(<PrintAction />);
    await user.tab();
    expect(await screen.findByRole("tooltip")).toHaveTextContent("Print");
  });

  it("leaves the trigger's own action alone", async () => {
    const user = userEvent.setup();
    const onClick = vi.fn();
    render(<PrintAction onClick={onClick} />);
    await user.click(screen.getByRole("button", { name: "Print" }));
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it("can be held open or shut by the caller", () => {
    const { rerender } = render(
      <Tooltip open>
        <TooltipTrigger asChild>
          <Button aria-label="Print">
            <svg />
          </Button>
        </TooltipTrigger>
        <TooltipContent>Print</TooltipContent>
      </Tooltip>,
    );
    expect(screen.getByRole("tooltip")).toHaveTextContent("Print");
    expect(document.querySelector('[data-slot="tooltip-content"]')).not.toBeNull();
    rerender(
      <Tooltip open={false}>
        <TooltipTrigger asChild>
          <Button aria-label="Print">
            <svg />
          </Button>
        </TooltipTrigger>
        <TooltipContent>Print</TooltipContent>
      </Tooltip>,
    );
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
  });

  it("is not shown for a disabled trigger", async () => {
    const user = userEvent.setup();
    render(
      <Tooltip>
        <TooltipTrigger asChild>
          <Button aria-label="Print" disabled>
            <svg />
          </Button>
        </TooltipTrigger>
        <TooltipContent>Print</TooltipContent>
      </Tooltip>,
    );
    await user.tab();
    expect(screen.getByRole("button", { name: "Print" })).not.toHaveFocus();
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
  });
});
