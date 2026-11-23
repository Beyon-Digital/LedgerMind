import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import { ContextChip } from "./ContextChip";

afterEach(cleanup);

it("names the kind in words, shows the record's name, and removes on request", async () => {
  const onRemove = vi.fn();
  render(
    <ContextChip
      record={{ kind: "bank_line", id: "l1", label: "NEFT credit, 2026-06-18" }}
      onRemove={onRemove}
    />,
  );
  const chip = screen.getByRole("group", { name: "Record in context" });
  expect(chip).toHaveTextContent("Bank line");
  expect(chip).toHaveTextContent("NEFT credit, 2026-06-18");
  await userEvent.click(
    screen.getByRole("button", { name: "Remove NEFT credit, 2026-06-18 from this message" }),
  );
  expect(onRemove).toHaveBeenCalledOnce();
});

it("cannot be removed while a message is being sent", () => {
  render(
    <ContextChip
      record={{ kind: "invoice", id: "i1", label: "INV-1" }}
      disabled
      onRemove={() => undefined}
    />,
  );
  expect(screen.getByRole("button", { name: "Remove INV-1 from this message" })).toBeDisabled();
});
