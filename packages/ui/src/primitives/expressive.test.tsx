import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { Button } from "./button";
import { CollapsingRow } from "./collapsing-row";
import { CompletionHero, Skeleton } from "./feedback";
import { toast, Toaster } from "./toast";
import { useFlash } from "./use-flash";

describe("Button pending and succeeded (ADR-0013)", () => {
  it("is busy, keeps its label and ignores clicks while pending", () => {
    const onClick = vi.fn();
    render(
      <Button pending onClick={onClick}>
        Save
      </Button>,
    );
    const button = screen.getByRole("button", { name: "Save" });
    expect(button).toHaveAttribute("aria-busy", "true");
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(button).not.toBeDisabled();
    fireEvent.click(button);
    expect(onClick).not.toHaveBeenCalled();
  });

  it("does not submit a form while pending", () => {
    const onSubmit = vi.fn((event: React.FormEvent) => event.preventDefault());
    render(
      <form onSubmit={onSubmit}>
        <Button type="submit" pending>
          Save
        </Button>
      </form>,
    );
    fireEvent.click(screen.getByRole("button"));
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("shows a mark and keeps the label for assistive tech when succeeded", () => {
    const { container } = render(<Button succeeded>Save</Button>);
    expect(container.querySelector('[data-slot="success-mark"]')).not.toBeNull();
    expect(screen.getByRole("button", { name: "Save" })).not.toHaveAttribute("aria-busy");
  });

  it("clicks normally when neither is set", () => {
    const onClick = vi.fn();
    render(<Button onClick={onClick}>Go</Button>);
    fireEvent.click(screen.getByRole("button"));
    expect(onClick).toHaveBeenCalledTimes(1);
  });
});

describe("toast", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    act(() => toast.clear());
    vi.useRealTimers();
  });

  it("shows a message and removes it after its duration", () => {
    render(<Toaster />);
    act(() => {
      toast.success("Item saved", { duration: 1000 });
    });
    expect(screen.getAllByText("Item saved").length).toBeGreaterThan(0);
    act(() => {
      vi.advanceTimersByTime(1500);
    });
    expect(screen.queryAllByText("Item saved")).toHaveLength(0);
  });

  it("runs the action and offers a dismiss control", () => {
    const undo = vi.fn();
    render(<Toaster />);
    act(() => {
      toast.info("Row removed", { action: { label: "Undo", onClick: undo } });
    });
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(undo).toHaveBeenCalledTimes(1);
  });

  it("keeps at most three toasts", () => {
    render(<Toaster />);
    act(() => {
      toast.success("one");
      toast.success("two");
      toast.success("three");
      toast.success("four");
    });
    expect(screen.queryAllByText("one")).toHaveLength(0);
    expect(screen.getAllByText("four").length).toBeGreaterThan(0);
  });
});

describe("CompletionHero", () => {
  it("announces the title with one detail line and the next action", () => {
    render(
      <CompletionHero
        title="Bill approved"
        detail="It will go out on the due date."
        primary={<Button variant="primary">View bill</Button>}
      />,
    );
    const region = screen.getByRole("status");
    expect(region).toHaveAttribute("data-slot", "completion-hero");
    expect(screen.getByRole("heading", { name: "Bill approved" })).toBeInTheDocument();
    expect(screen.getByText("It will go out on the due date.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "View bill" })).toBeInTheDocument();
    expect(region.querySelector('[data-slot="success-mark"]')).not.toBeNull();
  });
});

describe("CollapsingRow", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("calls onCollapsed once after leaving, even without a transition", () => {
    const onCollapsed = vi.fn();
    const { rerender } = render(
      <CollapsingRow leaving={false} onCollapsed={onCollapsed}>
        <p>Row</p>
      </CollapsingRow>,
    );
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(onCollapsed).not.toHaveBeenCalled();
    rerender(
      <CollapsingRow leaving tone="neutral" onCollapsed={onCollapsed}>
        <p>Row</p>
      </CollapsingRow>,
    );
    expect(screen.getByText("Row").parentElement?.parentElement).toHaveAttribute(
      "data-leaving",
      "true",
    );
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(onCollapsed).toHaveBeenCalledTimes(1);
  });
});

describe("useFlash", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("is true for the window after the trigger, then false", () => {
    const { result, rerender } = renderHook(({ on }) => useFlash(on, 500), {
      initialProps: { on: false },
    });
    expect(result.current).toBe(false);
    rerender({ on: true });
    expect(result.current).toBe(true);
    act(() => {
      vi.advanceTimersByTime(600);
    });
    expect(result.current).toBe(false);
  });
});

describe("Skeleton", () => {
  it("pulses and stays hidden from assistive tech", () => {
    const { container } = render(<Skeleton className="h-4" />);
    const el = container.querySelector('[data-slot="skeleton"]');
    expect(el).toHaveAttribute("aria-hidden", "true");
    expect(el?.className).toContain("motion-pulse");
  });
});
