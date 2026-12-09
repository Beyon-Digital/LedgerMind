import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Trash2, Truck } from "@finops/ui/icons";
import { afterEach, describe, expect, it, vi } from "vitest";

import { HeaderAction, HeaderOverflow } from "./HeaderAction";

function setViewport(width: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  act(() => {
    window.dispatchEvent(new Event("resize"));
  });
}

afterEach(() => {
  cleanup();
  setViewport(1024);
});

describe("header actions", () => {
  it("names an icon button by its label and words only the primary, on a wide screen", () => {
    setViewport(1280);
    render(
      <>
        <HeaderAction icon={Truck} label="Move stock" onClick={() => undefined} />
        <HeaderAction icon={Truck} label="Receive stock" primary onClick={() => undefined} />
      </>,
    );
    expect(screen.getByRole("button", { name: "Move stock" })).toBeInTheDocument();
    expect(screen.getByText("Move stock")).toHaveClass("sr-only");
    expect(screen.getByText("Receive stock")).not.toHaveClass("sr-only");
  });

  it("gathers secondary actions into one menu on a phone", async () => {
    setViewport(375);
    const move = vi.fn();
    render(
      <HeaderOverflow
        actions={[
          { icon: Truck, label: "Move stock", onClick: move },
          { icon: Trash2, label: "Write off", danger: true, onClick: () => undefined },
        ]}
      />,
    );
    expect(screen.queryByRole("button", { name: "Move stock" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "More actions" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: "Move stock" }));
    expect(move).toHaveBeenCalledOnce();
  });
});
