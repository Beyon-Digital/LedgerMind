import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { Confirmation, ConfirmationOutcomeMark } from "./confirmation";
import { TraceIcon } from "./trace";

describe("Confirmation decided state (ADR-0013)", () => {
  it("is neutral while waiting and takes the success border once approved", () => {
    const { rerender } = render(<Confirmation aria-label="Change" />);
    const section = screen.getByLabelText("Change");
    expect(section).not.toHaveAttribute("data-decided");
    expect(section.className).toContain("border-border-strong");
    rerender(<Confirmation aria-label="Change" decided="approved" />);
    expect(screen.getByLabelText("Change")).toHaveAttribute("data-decided", "approved");
    expect(screen.getByLabelText("Change").className).toContain("border-success");
  });

  it("keeps a rejection neutral and uses a plain icon, not the success mark", () => {
    const { container } = render(
      <Confirmation aria-label="Change" decided="rejected">
        <ConfirmationOutcomeMark decided="rejected" />
      </Confirmation>,
    );
    expect(screen.getByLabelText("Change").className).not.toContain("border-success");
    expect(container.querySelector('[data-slot="success-mark"]')).toBeNull();
  });

  it("draws the success mark for an approval", () => {
    const { container } = render(<ConfirmationOutcomeMark decided="approved" />);
    expect(container.querySelector('[data-slot="success-mark"]')).not.toBeNull();
  });
});

describe("TraceIcon", () => {
  it("settles the check only when a running step finishes", () => {
    const { container, rerender } = render(<TraceIcon status="done" />);
    expect(container.querySelector(".motion-mark-lively")).toBeNull();
    rerender(<TraceIcon status="running" />);
    rerender(<TraceIcon status="done" />);
    expect(container.querySelector(".motion-mark-lively")).not.toBeNull();
  });
});
