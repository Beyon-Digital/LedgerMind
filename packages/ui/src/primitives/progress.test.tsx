import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { Progress } from "./progress";

function indicator(): HTMLElement {
  return document.querySelector<HTMLElement>('[data-slot="progress-indicator"]')!;
}

describe("Progress", () => {
  it("is a named progressbar with its value as numbers and as text", () => {
    render(<Progress aria-label="Import" value={25} />);
    const bar = screen.getByRole("progressbar", { name: "Import" });
    expect(bar).toHaveAttribute("aria-valuemin", "0");
    expect(bar).toHaveAttribute("aria-valuemax", "100");
    expect(bar).toHaveAttribute("aria-valuenow", "25");
    expect(bar).toHaveAttribute("aria-valuetext", "25%");
    expect(bar).toHaveAttribute("data-slot", "progress");
    expect(indicator().style.transform).toBe("translateX(-75%)");
  });

  it("takes its own scale and the caller's words for the value", () => {
    render(<Progress aria-label="Returns" value={3} max={12} valueText="3 of 12 filed" />);
    const bar = screen.getByRole("progressbar", { name: "Returns" });
    expect(bar).toHaveAttribute("aria-valuemax", "12");
    expect(bar).toHaveAttribute("aria-valuenow", "3");
    expect(bar).toHaveAttribute("aria-valuetext", "3 of 12 filed");
    expect(indicator().style.transform).toBe("translateX(-75%)");
  });

  it("follows the value it is given", () => {
    const { rerender } = render(<Progress aria-label="Import" value={0} />);
    const bar = screen.getByRole("progressbar");
    expect(bar).toHaveAttribute("aria-valuenow", "0");
    expect(indicator().style.transform).toBe("translateX(-100%)");
    rerender(<Progress aria-label="Import" value={100} />);
    expect(bar).toHaveAttribute("aria-valuenow", "100");
    expect(bar).toHaveAttribute("aria-valuetext", "100%");
    expect(bar).toHaveAttribute("data-state", "complete");
    expect(indicator().style.transform).toBe("translateX(-0%)");
  });

  it("holds a value outside the range to the range", () => {
    const { rerender } = render(<Progress aria-label="Import" value={140} />);
    const bar = screen.getByRole("progressbar");
    expect(bar).toHaveAttribute("aria-valuenow", "100");
    rerender(<Progress aria-label="Import" value={-5} />);
    expect(bar).toHaveAttribute("aria-valuenow", "0");
    rerender(<Progress aria-label="Import" value={Number.NaN} />);
    expect(bar).toHaveAttribute("aria-valuenow", "0");
    expect(bar).toHaveAttribute("aria-valuetext", "0%");
  });

  it("can be named by a visible heading, and moves only through the shared preset", () => {
    render(
      <>
        <h2 id="close-heading">Month-end close</h2>
        <Progress aria-labelledby="close-heading" value={50} />
      </>,
    );
    expect(screen.getByRole("progressbar", { name: "Month-end close" })).toBeInTheDocument();
    expect(indicator().className).toContain("motion-progress");
  });
});
