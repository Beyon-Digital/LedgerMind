import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ApiError,
  copilotApi,
  type AiCredits,
  type CopilotConversation,
  type CopilotMessage,
  type CopilotRun,
} from "../../lib/copilot-api";
import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { CopilotPanel } from "./CopilotPanel";

vi.mock("../../lib/finance", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/finance")>()),
  usePrimaryBook: () => ({ data: "book-1" }),
}));
vi.mock("../../lib/copilot-events", () => ({
  subscribeRunEvents: vi.fn(async () => undefined),
}));

const CONVERSATION: CopilotConversation = {
  id: "c-1",
  owner_user_id: "user-1",
  title: "Overdue invoices",
  status: "active",
  summary: null,
  archived_at: null,
  created_at: "2026-12-01T00:00:00+00:00",
  updated_at: "2026-12-01T00:00:00+00:00",
};
const RUN: CopilotRun = {
  id: "run-1",
  conversation_id: "c-1",
  status: "completed",
  mode: "ask",
  provider_id: "fixture",
  model_id: "fixture-model",
  last_sequence: 1,
  step_budget: 8,
  tool_call_budget: 8,
  token_budget: null,
  tokens_used: 0,
  steps_used: 1,
  deadline: null,
  error: null,
  idempotency_key: null,
  proposed_by_user_id: "user-1",
  cancellation_requested_at: null,
  started_at: "2026-12-01T00:00:00+00:00",
  finished_at: "2026-12-01T00:00:00+00:00",
  updated_at: "2026-12-01T00:00:00+00:00",
  credits_charged: "1.250000",
};
const message = (over: Partial<CopilotMessage>): CopilotMessage => ({
  id: "m-1",
  conversation_id: "c-1",
  run_id: "run-1",
  role: "user",
  content: "Who owes me money?",
  context_refs: [],
  attachment_ids: [],
  model_id: null,
  created_at: "2026-12-01T00:00:00+00:00",
  ...over,
});
const MESSAGES = [
  message({}),
  message({ id: "m-2", role: "assistant", content: "Two invoices are overdue." }),
];
const CREDITS: AiCredits = {
  balance: "40.000000",
  unit: "credits",
  enforced: true,
  recent: [],
  next_cursor: null,
};

const clients: QueryClient[] = [];
function mount(variant: "page" | "docked" = "page") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <CopilotPanel
        tenant="tenant-a"
        conversationId="c-1"
        variant={variant}
        onConversationStarted={() => undefined}
      />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "tenant-a", label: "Alpha" }],
    active_tenant_context: "tenant-a",
  });
  window.history.replaceState({}, "", "/app/ask?conversation=c-1");
  vi.spyOn(copilotApi, "models").mockResolvedValue({
    models: [
      {
        provider_id: "fixture",
        model_id: "fixture-model",
        available: true,
        auto_default: true,
        tools: true,
        structured_output: true,
        vision: false,
      },
    ],
    auto: null,
  });
  vi.spyOn(copilotApi, "conversation").mockResolvedValue({
    conversation: CONVERSATION,
    messages: MESSAGES,
  });
  vi.spyOn(copilotApi, "run").mockResolvedValue({ run: RUN });
  vi.spyOn(copilotApi, "credits").mockResolvedValue(CREDITS);
  vi.spyOn(copilotApi, "capabilities").mockResolvedValue({
    domains: [],
    document_trigger_active: null,
  });
});
afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
  vi.restoreAllMocks();
  clearWorkspace();
});

const answerRow = async () => {
  await screen.findByText("Two invoices are overdue.");
  return screen.findByRole("group", { name: "Reply actions" });
};

describe("the row under the answer in the panel", () => {
  it("draws copy, rating, share and retry under the last answer, and what it cost", async () => {
    mount();
    await answerRow();
    for (const name of ["Copy reply", "Good reply", "Bad reply", "Share reply", "Retry"])
      expect(await screen.findByRole("button", { name })).toBeVisible();
    expect(await screen.findByText("1.25 credits")).toBeVisible();
  });

  it("starts the buttons from the ratings the server sent", async () => {
    vi.mocked(copilotApi.conversation).mockResolvedValue({
      conversation: CONVERSATION,
      messages: MESSAGES,
      feedback: { "m-2": { rating: "down", comment: "Wrong total" } },
    });
    mount();
    await answerRow();
    expect(screen.getByRole("button", { name: "Bad reply" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(screen.getByRole("button", { name: "Good reply" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
  });

  it("saves a thumbs up at once, and keeps it after the server answers", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "setMessageFeedback").mockResolvedValue({
      message_id: "m-2",
      rating: "up",
      comment: null,
    });
    mount();
    await answerRow();
    await user.click(screen.getByRole("button", { name: "Good reply" }));
    expect(copilotApi.setMessageFeedback).toHaveBeenCalledWith("m-2", "up", undefined);
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Good reply" })).toHaveAttribute(
        "aria-pressed",
        "true",
      ),
    );
  });

  it("saves a thumbs down with its comment, then clears it with a second press", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "setMessageFeedback").mockResolvedValue({
      message_id: "m-2",
      rating: "down",
      comment: "Wrong total",
    });
    vi.spyOn(copilotApi, "clearMessageFeedback").mockResolvedValue({
      message_id: "m-2",
      rating: null,
      comment: null,
    });
    mount();
    await answerRow();
    await user.click(screen.getByRole("button", { name: "Bad reply" }));
    await user.type(
      await screen.findByRole("textbox", { name: "What went wrong?" }),
      "Wrong total",
    );
    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(copilotApi.setMessageFeedback).toHaveBeenCalledWith("m-2", "down", "Wrong total");
    const down = screen.getByRole("button", { name: "Bad reply" });
    await waitFor(() => expect(down).toHaveAttribute("aria-pressed", "true"));
    await user.click(down);
    expect(copilotApi.clearMessageFeedback).toHaveBeenCalledWith("m-2");
    await waitFor(() => expect(down).toHaveAttribute("aria-pressed", "false"));
  });

  it("puts a rating back when the server refuses it", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "setMessageFeedback").mockRejectedValue(new Error("Not found (404)"));
    mount();
    await answerRow();
    await user.click(screen.getByRole("button", { name: "Good reply" }));
    expect(await screen.findByText("Couldn't save your rating.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Good reply" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
  });

  it("retries the last answer: starts the run again and streams it in place of the old answer", async () => {
    const user = userEvent.setup();
    const retried: CopilotRun = { ...RUN, id: "run-2", status: "running", credits_charged: null };
    vi.mocked(copilotApi.run).mockImplementation(async (id) => ({
      run: id === "run-2" ? retried : RUN,
    }));
    vi.spyOn(copilotApi, "retryRun").mockResolvedValue({ run: retried });
    mount();
    await answerRow();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(copilotApi.retryRun).toHaveBeenCalledWith("run-1", expect.anything());
    await waitFor(() => expect(copilotApi.run).toHaveBeenCalledWith("run-2", expect.anything()));
    // The run is live: no retry offered, and the answer it replaces is out of the way.
    await waitFor(() => expect(screen.queryByRole("button", { name: "Retry" })).toBeNull());
    expect(screen.queryByText("Two invoices are overdue.")).not.toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("Copilot is working");
  });

  it("shows a retry's error where a send's error shows, with no resend button", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "retryRun").mockRejectedValue(new Error("Only the last answer (409)"));
    mount();
    await answerRow();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Only the last answer (409)");
    expect(screen.queryByRole("button", { name: "Try sending again" })).not.toBeInTheDocument();
    expect(screen.getByText("Two invoices are overdue.")).toBeVisible();
  });
});

describe("running out of AI credits", () => {
  const refused = () => new ApiError(402, "network", "INSUFFICIENT_CREDITS (402)");

  it("says so in one line when a message is refused, keeps the draft and refreshes the balance", async () => {
    vi.spyOn(copilotApi, "startRun").mockRejectedValue(refused());
    mount();
    await answerRow();
    await screen.findByRole("button", { name: "AI credits: 40" });
    vi.mocked(copilotApi.credits).mockResolvedValue({ ...CREDITS, balance: "0.000000" });
    fireEvent.change(screen.getByRole("textbox", { name: "Message Copilot" }), {
      target: { value: "And the bills?" },
    });
    await waitFor(() => expect(screen.getByRole("button", { name: "Send message" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("You're out of AI credits.");
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue("And the bills?");
    expect(screen.queryByRole("button", { name: "Try sending again" })).not.toBeInTheDocument();
    expect(screen.queryByText(/INSUFFICIENT_CREDITS/)).not.toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "AI credits: 0" })).toBeVisible();
  });

  it("says the same when a retry is refused", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "retryRun").mockRejectedValue(refused());
    mount();
    await answerRow();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("You're out of AI credits.");
    expect(screen.getByText("Two invoices are overdue.")).toBeVisible();
  });

  it("refreshes the balance when a run that was live settles", async () => {
    const user = userEvent.setup();
    const retried: CopilotRun = { ...RUN, id: "run-2", status: "running", credits_charged: null };
    let finished = false;
    vi.mocked(copilotApi.run).mockImplementation(async (id) => ({
      run:
        id === "run-2"
          ? finished
            ? { ...retried, status: "completed", credits_charged: "2.000000" }
            : retried
          : RUN,
    }));
    vi.spyOn(copilotApi, "retryRun").mockResolvedValue({ run: retried });
    mount();
    await answerRow();
    await screen.findByRole("button", { name: "AI credits: 40" });
    const before = vi.mocked(copilotApi.credits).mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(copilotApi.run).toHaveBeenCalledWith("run-2", expect.anything()));
    expect(vi.mocked(copilotApi.credits).mock.calls.length).toBe(before);
    // The run ends: the next read of its row says so.
    finished = true;
    vi.mocked(copilotApi.credits).mockResolvedValue({ ...CREDITS, balance: "38.000000" });
    await waitFor(() => expect(copilotApi.credits).toHaveBeenCalledTimes(before + 1), {
      timeout: 5000,
    });
    expect(
      await screen.findByRole("button", { name: "AI credits: 38" }, { timeout: 5000 }),
    ).toBeVisible();
  }, 15000);
});

describe("the credits button in each header", () => {
  it("is in the page header", async () => {
    mount("page");
    expect(await screen.findByRole("button", { name: "AI credits: 40" })).toBeVisible();
  });
});
