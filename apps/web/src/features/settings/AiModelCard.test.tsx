import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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
  signsInWithBrowser: vi.fn(() => false),
  localStatus: vi.fn(async () => ({ cloud: { connected: false } })),
}));

import { beginCloudConnect, localStatus, signsInWithBrowser } from "../../lib/auth";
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
    expect(notice).toHaveTextContent(/keep an encrypted record of each question and answer/i);
  });

  it("asks the person to sign in again when the sign-in lapsed and could not be renewed", async () => {
    vi.mocked(localStatus).mockResolvedValueOnce({ cloud: { connected: false, expired: true } });
    mount();
    expect(await screen.findByText(/your sign-in expired/i)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Sign in again" }));
    expect(beginCloudConnect).toHaveBeenCalled();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("says when the sign-in goes on in the browser, and can be started again", async () => {
    vi.mocked(signsInWithBrowser).mockReturnValueOnce(true);
    mount();
    const button = await screen.findByRole("button", { name: "Sign in for LedgerMind AI" });
    await userEvent.click(button);
    expect(await screen.findByRole("status")).toHaveTextContent("Continue in your browser.");
    expect(button).toBeEnabled();
  });
});
