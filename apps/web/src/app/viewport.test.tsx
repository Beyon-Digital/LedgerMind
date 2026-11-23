import { act, cleanup, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { useElementWide } from "./viewport";

function Region({ min }: { min: number }): React.JSX.Element {
  const ref = useRef<HTMLDivElement>(null);
  const wide = useElementWide(ref, min);
  return <div ref={ref}>{wide ? "wide" : "narrow"}</div>;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("useElementWide", () => {
  it("counts an element that has not been laid out as wide, so nothing flashes compact", () => {
    render(<Region min={640} />);
    expect(screen.getByText("wide")).toBeVisible();
  });

  it("follows the element's own width as it is resized, not the window's", () => {
    let width = 900;
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(() => width);
    let notify: () => void = () => undefined;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          notify = callback;
        }
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    render(<Region min={640} />);
    expect(screen.getByText("wide")).toBeVisible();
    width = 639;
    act(() => notify());
    expect(screen.getByText("narrow")).toBeVisible();
    width = 640;
    act(() => notify());
    expect(screen.getByText("wide")).toBeVisible();
  });
});
