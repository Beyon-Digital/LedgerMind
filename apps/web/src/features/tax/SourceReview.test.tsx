import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import * as client from "@finops/api-client";
import { SourceReview } from "./SourceReview";
afterEach(() => vi.restoreAllMocks());
it("reads the live extraction envelope and displays source text", async () => {
  vi.spyOn(client, "requestJson").mockResolvedValue({
    extraction: { text: "Invoice INV1: IGST 18.0225" },
  });
  render(<SourceReview source="media:11111111-1111-1111-1111-111111111111" />);
  fireEvent.click(screen.getByRole("button", { name: "Read document text" }));
  await screen.findByText("Invoice INV1: IGST 18.0225");
});
it("does not fetch arbitrary source URLs or treat them as media IDs", () => {
  const request = vi.spyOn(client, "requestJson");
  render(<SourceReview source="https://example.invalid/private" />);
  expect(screen.queryByRole("button", { name: "Read document text" })).not.toBeInTheDocument();
  expect(request).not.toHaveBeenCalled();
});
it("ignores extraction results after the reviewed source changes", async () => {
  let resolve!: (value: unknown) => void;
  vi.spyOn(client, "requestJson").mockReturnValue(
    new Promise((done) => {
      resolve = done;
    }),
  );
  const view = render(<SourceReview source="media:11111111-1111-1111-1111-111111111111" />);
  fireEvent.click(screen.getByRole("button", { name: "Read document text" }));
  view.rerender(<SourceReview source="media:22222222-2222-2222-2222-222222222222" />);
  await act(async () => {
    resolve({ extraction: { text: "OLD SOURCE AMOUNT 18.00" } });
  });
  expect(screen.queryByText("OLD SOURCE AMOUNT 18.00")).not.toBeInTheDocument();
});
