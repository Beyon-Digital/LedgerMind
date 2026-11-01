import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import * as client from "@finops/api-client";
import { SourceReview } from "./SourceReview";
afterEach(() => vi.restoreAllMocks());
it("reads the metadata-bearing extraction envelope and preserves exact suggested amounts", async () => {
  const source = "media:11111111-1111-1111-1111-111111111111";
  const text = "Invoice number: INV1\nIGST 18.0225";
  const request = vi.spyOn(client, "requestJson").mockResolvedValue({
    extraction: {
      object: { id: source.slice(6) },
      text,
      cached: false,
      engine: "pdf-text-v1",
      pages: [{ page: 1, text, method: "embedded" }],
      warnings: [],
    },
  });
  const onFields = vi.fn();
  render(<SourceReview source={source} onFields={onFields} />);
  fireEvent.click(screen.getByRole("button", { name: "Read document text" }));
  await screen.findByText(/Invoice number: INV1/);
  expect(request).toHaveBeenCalledWith(`/api/v1/media/${source.slice(6)}/extract`, {
    method: "POST",
  });
  expect(onFields).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Use these fields for review" }));
  expect(onFields).toHaveBeenCalledWith({
    reviewed: false,
    invoice_number: "INV1",
    igst: "18.0225",
  });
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
