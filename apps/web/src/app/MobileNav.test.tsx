import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Drawer, DrawerContent } from "@finops/ui/primitives";

import { MobileTabBar } from "./MobileTabBar";

afterEach(() => {
  cleanup();
  window.history.replaceState({}, "", "/");
});

function bar(active: string | null, count = 0, onMenu: () => void = () => undefined) {
  const client = new QueryClient();
  const tree = (id: string | null) => (
    <QueryClientProvider client={client}>
      <MobileTabBar active={id} count={count} onMenu={onMenu} />
    </QueryClientProvider>
  );
  const utils = render(tree(active));
  return { show: (id: string | null) => utils.rerender(tree(id)) };
}

describe("bottom bar", () => {
  it("names Home, Inbox, New, Copilot and Menu, in that order", () => {
    bar("home");
    const nav = screen.getByRole("navigation", { name: "Primary mobile" });
    const labels = Array.from(nav.querySelectorAll("a, button")).map((tab) => tab.textContent);
    expect(labels).toEqual(["Home", "Inbox", "New", "Copilot", "Menu"]);
  });

  it("marks the open tab alone, with its name kept for screen readers", () => {
    const { show } = bar("home");
    expect(screen.getByRole("link", { name: "Home" })).toHaveAttribute("aria-current", "page");
    show("inbox");
    expect(screen.getByRole("link", { name: "Inbox" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "Home" })).not.toHaveAttribute("aria-current");
    for (const name of ["Home", "Inbox", "Copilot"]) {
      expect(screen.getByRole("link", { name }).querySelector(".sr-only")).toHaveTextContent(name);
    }
  });

  it("marks nothing on a page that is not one of the tabs", () => {
    bar("sales");
    expect(screen.queryByRole("link", { current: "page" })).not.toBeInTheDocument();
  });

  it("opens a tab's page, the menu and + New", async () => {
    const menu = vi.fn();
    bar("home", 3, menu);
    await userEvent.click(screen.getByRole("link", { name: /^Inbox\W+3 waiting$/ }));
    expect(window.location.pathname).toBe("/app/tasks");
    await userEvent.click(screen.getByRole("button", { name: "Menu" }));
    expect(menu).toHaveBeenCalledOnce();
    await userEvent.click(screen.getByRole("button", { name: "New" }));
    expect(await screen.findByRole("menuitem", { name: "Invoice" })).toBeVisible();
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
