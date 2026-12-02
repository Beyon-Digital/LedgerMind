import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Drawer, DrawerContent } from "@finops/ui/primitives";

import { MobileTabBar } from "./MobileTabBar";
import { DESTINATIONS } from "./nav";

afterEach(() => {
  cleanup();
  window.history.replaceState({}, "", "/");
});

const tabs = DESTINATIONS.slice(0, 4);

describe("bottom tabs", () => {
  it("marks the open tab and moves one indicator under it", () => {
    const { rerender } = render(<MobileTabBar entries={tabs} active="home" />);
    expect(screen.getByRole("link", { name: "Home" })).toHaveAttribute("aria-current", "page");
    const indicator = screen.getByTestId("tab-indicator");
    expect(indicator.style.translate).toBe("0% 0");
    rerender(<MobileTabBar entries={tabs} active="tasks" />);
    expect(screen.getByRole("link", { name: "Tasks" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "Home" })).not.toHaveAttribute("aria-current");
    expect(indicator.style.translate).toBe("200% 0");
  });

  it("marks nothing on a page that is not one of the tabs", () => {
    render(<MobileTabBar entries={tabs} active="tools" />);
    expect(screen.getByTestId("tab-indicator").style.opacity).toBe("0");
    expect(screen.queryByRole("link", { current: "page" })).not.toBeInTheDocument();
  });

  it("opens a tab's page", async () => {
    render(<MobileTabBar entries={tabs} active="home" />);
    await userEvent.click(screen.getByRole("link", { name: "Money" }));
    expect(window.location.pathname).toBe("/app/money");
  });
});

function Harness({ onSwipe }: { onSwipe?: () => void }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        Open sidebar
      </button>
      <Drawer open={open} onOpenChange={setOpen}>
        <DrawerContent
          title="LedgerMind"
          onSwipeClose={() => {
            onSwipe?.();
            setOpen(false);
          }}
        >
          <a href="/app/home">Home</a>
        </DrawerContent>
      </Drawer>
    </>
  );
}

describe("side drawer", () => {
  const open = async () => {
    await userEvent.click(screen.getByRole("button", { name: "Open sidebar" }));
    return screen.findByRole("dialog", { name: "LedgerMind" });
  };

  it("closes on Escape and on its close button, returning focus", async () => {
    render(<Harness />);
    await open();
    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByRole("button", { name: "Open sidebar" })).toHaveFocus();
    await open();
    await userEvent.click(screen.getByRole("button", { name: "Close navigation" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("closes on a swipe towards the edge, not on a scroll or a short drag", async () => {
    const swiped = vi.fn();
    render(<Harness onSwipe={swiped} />);
    const drawer = await open();
    const drag = (from: [number, number], to: [number, number]) => {
      // A real touch event carries both lists; Radix's scroll lock reads both.
      const start = { clientX: from[0], clientY: from[1] };
      fireEvent.touchStart(drawer, { touches: [start], changedTouches: [start] });
      fireEvent.touchEnd(drawer, { changedTouches: [{ clientX: to[0], clientY: to[1] }] });
    };
    drag([200, 100], [170, 100]); // too short
    drag([200, 100], [110, 400]); // a scroll
    drag([100, 100], [220, 100]); // the wrong way
    expect(swiped).not.toHaveBeenCalled();
    drag([240, 100], [120, 112]);
    expect(swiped).toHaveBeenCalledOnce();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });
});
