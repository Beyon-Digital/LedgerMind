import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { gstApi } from "@finops/api-client";
import { GstReturnPanel } from "./GstReturnPanel";
const clients: QueryClient[] = [];
beforeEach(() => {
  vi.spyOn(gstApi, "draft").mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  clients.forEach((c) => c.clear());
  clients.length = 0;
  vi.restoreAllMocks();
});
function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <GstReturnPanel tenant="tenant-a" />
    </QueryClientProvider>,
  );
}
it("offers a guided draft and never suggests an empty register is a nil return", async () => {
  mount();
  await screen.findByRole("heading", { name: "Let’s prepare your GST" });
  fireEvent.click(screen.getByRole("button", { name: /Review totals/ }));
  expect(screen.getByText(/empty register does not mean a nil return/)).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: /Export/ }));
  expect(screen.getByRole("button", { name: "Download draft working papers" })).toBeDisabled();
});
it("shows load failures with a retry instead of inventing an empty draft", async () => {
  vi.mocked(gstApi.draft).mockRejectedValue(new Error("Access denied"));
  mount();
  await screen.findByText("Access denied");
  expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Save draft" })).not.toBeInTheDocument();
});
it("preserves the payload and idempotency key after a failed save", async () => {
  const save = vi.spyOn(gstApi, "save").mockRejectedValue(new Error("Connection interrupted"));
  mount();
  await screen.findByRole("heading", { name: "Let’s prepare your GST" });
  fireEvent.change(screen.getByLabelText("Business name"), {
    target: { value: "Fixture company" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
  await screen.findByText("Connection interrupted");
  fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
  await screen.findByText("Connection interrupted");
  expect(save).toHaveBeenCalledTimes(2);
  expect(save.mock.calls[0]).toEqual(save.mock.calls[1]);
});
