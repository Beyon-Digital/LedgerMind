import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { forgetEverything, readMemory, recordFacts } from "../lib/adaptive/store";
import * as preferences from "../lib/preferences";
import { CopilotContextProvider } from "./copilot-context";
import { SuggestedActions } from "./SuggestedActions";

afterEach(() => {
  cleanup();
  forgetEverything();
  vi.restoreAllMocks();
  window.history.replaceState(null, "", "/");
});

function renderOn(path: string, denied: string[] = []) {
  vi.spyOn(preferences, "getDeniedOperations").mockResolvedValue(new Set(denied));
  render(
    <QueryClientProvider client={new QueryClient()}>
      <CopilotContextProvider>
        <SuggestedActions path={path} />
      </CopilotContextProvider>
    </QueryClientProvider>,
  );
}

describe("suggested actions row", () => {
  it("shows nothing until there is a reason to", () => {
    renderOn("/app/home");
    expect(screen.queryByRole("group", { name: "Suggested actions" })).not.toBeInTheDocument();
  });

  it("offers what the data calls for, opens it, and keeps the rest under More", async () => {
    recordFacts("default", { billsToReview: 2 });
    renderOn("/app/home");
    const review = screen.getByRole("button", { name: /Review bills/ });
    expect(review).toHaveTextContent("2");
    await userEvent.click(screen.getByRole("button", { name: "More actions" }));
    expect(await screen.findByRole("menuitem", { name: "View reports" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    await userEvent.click(review);
    expect(window.location.pathname).toBe("/app/money/bills");
  });

  it("remembers a document handed to Copilot", async () => {
    recordFacts("default", { postings: 0 });
    renderOn("/app/home");
    await userEvent.click(screen.getByRole("button", { name: "Hand Copilot a document" }));
    expect(readMemory("default").visits.map((visit) => visit.to)).toEqual(["hand:document"]);
  });

  it("drops what the person is not allowed to do", async () => {
    recordFacts("default", { expectedStatements: 1 });
    renderOn("/app/home", ["banking.import.stage"]);
    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: /Import a bank statement/ }),
      ).not.toBeInTheDocument(),
    );
  });

  it("stays off forms and decision screens", () => {
    recordFacts("default", { needsYou: 3 });
    renderOn("/app/money/payments/approve");
    expect(screen.queryByRole("group", { name: "Suggested actions" })).not.toBeInTheDocument();
  });
});
