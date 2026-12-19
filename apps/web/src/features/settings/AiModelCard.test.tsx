import { cleanup, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../../lib/runtime-config", () => ({
  isLocalRuntime: () => true,
  runtimeConfig: () => ({ desktop: false }),
}));
vi.mock("../../lib/auth", () => ({
  authConfigured: () => true,
  beginCloudConnect: vi.fn(),
  connectModel: vi.fn(),
  disconnectCloud: vi.fn(),
  localStatus: vi.fn(async () => ({ cloud: { connected: false } })),
}));

import { AiModelCard } from "./AiModelCard";

afterEach(cleanup);

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <AiModelCard />
    </QueryClientProvider>,
  );
}

describe("the AI model card on this computer", () => {
  it("says the books stay here and only the Copilot text goes to LedgerMind's servers", async () => {
    mount();
    expect(await screen.findByRole("button", { name: "Sign in for LedgerMind AI" })).toBeVisible();
    expect(
      screen.getByText(/books stay on this computer/i, { exact: false }),
    ).toHaveTextContent(/text of what you ask Copilot is sent to our servers/i);
  });
});
