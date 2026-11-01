import React from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { ThemeProvider } from "@finops/ui-native";
import { gstApi } from "@finops/api-client";
import { GstReturnScreen } from "../src/screens/tax/GstReturnScreen";
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
jest.mock("../src/lib/documents", () => ({
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));
const clients: QueryClient[] = [];
beforeEach(() => {
  jest.spyOn(gstApi, "draft").mockResolvedValue(null);
});
afterEach(() => {
  clients.forEach((c) => c.clear());
  clients.length = 0;
  jest.restoreAllMocks();
});
function mount() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <ThemeProvider>
        <GstReturnScreen />
      </ThemeProvider>
    </QueryClientProvider>,
  );
}
it("offers review-only monthly steps and disables export without a saved revision", async () => {
  mount();
  await screen.findByText("Let’s prepare your GST");
  fireEvent.press(screen.getByText("3. Review totals"));
  expect(
    screen.getByText(/No documents does not mean a nil return/),
  ).toBeTruthy();
  fireEvent.press(screen.getByText("4. Export"));
  expect(
    screen.getByRole("button", { name: "Share draft working papers" }).props
      .accessibilityState.disabled,
  ).toBe(true);
});
it("shows access failures without creating an empty draft", async () => {
  jest.mocked(gstApi.draft).mockRejectedValue(new Error("Access denied"));
  mount();
  await screen.findByText("Access denied");
  expect(screen.queryByText("Save draft")).toBeNull();
});
