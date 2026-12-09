import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ExactAmount } from "./ExactAmount";

describe("large exact amount inspection", () => {
  it.each([
    ["999999999999999.9999", "₹99,99,99,99,99,99,999.9999"],
    ["-999999999999999.0001", "-₹99,99,99,99,99,99,999.0001"],
    ["999999999999999999999999.9999", "₹9,99,99,99,99,99,99,99,99,99,99,999.9999"],
    ["-999999999999999999999999.0001", "-₹9,99,99,99,99,99,99,99,99,99,99,999.0001"],
  ])("groups %s without rounding and exposes its full copyable value", (amount, expected) => {
    const view = render(<ExactAmount amount={amount} currencyContext="INR" />);
    const shown = view.container.querySelector("[data-exact-amount]");
    expect(shown).toHaveTextContent(expected);
    expect(shown?.getAttribute("data-exact-amount")).toBe(amount);
    expect(shown?.querySelectorAll("wbr").length).toBeGreaterThan(0);
    expect(shown?.querySelector(".lm-exact-group:last-of-type")).toHaveTextContent(
      amount.endsWith(".9999") ? "999.9999" : "999.0001",
    );
    fireEvent.click(screen.getByText("Exact amount in INR"));
    expect(screen.getByLabelText("Unformatted exact amount")).toHaveTextContent(amount);
  });
});
