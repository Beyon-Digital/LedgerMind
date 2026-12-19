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
  it("says what leaves the computer: the question and the parts of the books Copilot reads", async () => {
    mount();
    expect(await screen.findByRole("button", { name: "Sign in for LedgerMind AI" })).toBeVisible();
    const notice = screen.getByText(/stay on this computer/i, { exact: false });
    expect(notice).toHaveTextContent(/what you ask Copilot/i);
    expect(notice).toHaveTextContent(/parts of your books it reads to answer you/i);
    expect(notice).toHaveTextContent(/sent to our servers/i);
  });
});
