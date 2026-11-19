import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { ReadablePreview, readablePreview } from "./ReadablePreview";

const draft = {
  headline: "Draft invoice for Acme Ltd",
  amount: "236.0000",
  currency: "INR",
  net: "200.0000",
  tax: "36.0000",
  memo: "March consulting",
  lines: [{ description: "Consulting", quantity: "2", unit_price: "100", tax_code: "GST18" }],
  posts: false,
  effect: "Creates a draft invoice only. Nothing is posted until a person issues it.",
  undo: "A person can discard the draft.",
};

describe("readablePreview", () => {
  it("accepts a preview with a headline and ignores anything else", () => {
    expect(readablePreview(draft)?.headline).toBe("Draft invoice for Acme Ltd");
    expect(readablePreview({ amount: "1" })).toBeNull();
    expect(readablePreview(null)).toBeNull();
    expect(readablePreview("text")).toBeNull();
    expect(readablePreview([draft])).toBeNull();
  });

  it("drops malformed lines and non-string values", () => {
    const parsed = readablePreview({ ...draft, lines: [null, 3, { description: 7 }], amount: 5 });
    expect(parsed?.lines).toHaveLength(1);
    expect(parsed?.lines?.[0]?.description).toBeUndefined();
    expect(parsed?.amount).toBeNull();
  });
});

describe("ReadablePreview", () => {
  it("shows what changes, the exact amounts and how to undo it", () => {
    const parsed = readablePreview(draft);
    if (!parsed) throw new Error("expected a preview");
    render(<ReadablePreview preview={parsed} technical={{ kind: "INVOICE" }} />);
    expect(screen.getByRole("heading", { name: "Draft invoice for Acme Ltd" })).toBeTruthy();
    expect(screen.getByText("236.0000 INR")).toBeTruthy();
    expect(screen.getByText("36.0000 INR")).toBeTruthy();
    expect(screen.getByText("Consulting")).toBeTruthy();
    expect(screen.getByText("Tax code GST18")).toBeTruthy();
    expect(screen.getByText(/written by the assistant, not verified/)).toBeTruthy();
    expect(screen.getByText(/Nothing is posted/)).toBeTruthy();
    expect(screen.getByText(/discard the draft/)).toBeTruthy();
  });

  it("keeps the raw payload behind a closed disclosure", () => {
    const parsed = readablePreview(draft);
    if (!parsed) throw new Error("expected a preview");
    const { container } = render(
      <ReadablePreview preview={parsed} technical={{ kind: "INVOICE" }} />,
    );
    const details = container.querySelector("details");
    expect(details).toBeTruthy();
    expect(details?.hasAttribute("open")).toBe(false);
    expect(screen.getByText("Show technical details")).toBeTruthy();
  });

  it("labels a dispute reason as unverified assistant text", () => {
    const parsed = readablePreview({
      headline: "Dispute INV-0001",
      amount: "120.0000",
      currency: "USD",
      reason: "Wrong quantity delivered",
      effect: "Marks the open amount as disputed.",
    });
    if (!parsed) throw new Error("expected a preview");
    render(<ReadablePreview preview={parsed} />);
    expect(screen.getByText(/^Reason written by the assistant/)).toBeTruthy();
    expect(screen.getByText("Wrong quantity delivered")).toBeTruthy();
    expect(screen.queryByText("Show technical details")).toBeNull();
  });
});
