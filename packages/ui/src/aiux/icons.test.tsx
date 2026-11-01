import { render, screen } from "@testing-library/react";
import { glyphFor } from "@finops/icons";
import { describe, expect, it } from "vitest";
import { AiuxIcon } from "./icons";

describe("AiuxIcon", () => {
  it("resolves every supported agent icon through the shared set", () => {
    const names = [
      "check",
      "x",
      "warning",
      "info",
      "success",
      "error",
      "file",
      "image",
      "link",
      "tool",
      "clock",
      "spinner",
      "artifact",
      "citation",
      "attachment",
      "send",
      "copy",
      "chevron",
      "star",
    ];
    for (const name of names) {
      const { container, unmount } = render(<AiuxIcon name={name} />);
      expect(container.querySelector("svg path"), name).not.toBeNull();
      unmount();
    }
  });

  it("uses the shared artwork while preserving the accessible label and size", () => {
    render(<AiuxIcon name="warning" size="lg" label="Needs attention" />);
    const icon = screen.getByRole("img", { name: "Needs attention" });
    expect(icon).toHaveAttribute("width", "20");
    expect(icon).toHaveAttribute("viewBox", glyphFor("warning").viewBox);
    expect(icon.querySelector("path")).toHaveAttribute("d", glyphFor("warning").stroke?.[0]?.d);
    expect(icon).toHaveClass("aiux-icon");
  });

  it("uses a decorative fallback for unknown and inherited property names", () => {
    for (const name of ["new-agent-icon", "toString", "__proto__"]) {
      const { container, unmount } = render(<AiuxIcon name={name} size="sm" />);
      const icon = container.querySelector("svg");
      expect(icon).toHaveAttribute("aria-hidden", "true");
      expect(icon).toHaveAttribute("width", "12");
      expect(icon?.querySelector("circle")).toHaveAttribute("fill", "currentColor");
      unmount();
    }
  });
});
