import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  copilotApi,
  type CopilotConversation,
  type CopilotRun,
  type CopilotRunEvent,
} from "../../lib/copilot-api";
import {
  clearWorkspace,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../../lib/active-workspace";
import { navigate } from "../../lib/router";
import { AskPage } from "./AskPage";

const streamFixture = vi.hoisted(() => ({ events: [] as CopilotRunEvent[] }));
vi.mock("../../lib/copilot-events", () => ({
  subscribeRunEvents: vi.fn(
    async (_run: string, callbacks: { onEvent: (event: CopilotRunEvent) => void }) => {
      for (const event of streamFixture.events) callbacks.onEvent(event);
    },
  ),
}));

const CONVERSATION: CopilotConversation = {
  id: "conversation-1",
  owner_user_id: "user-1",
  title: "First conversation",
  status: "active",
  summary: null,
  archived_at: null,
  created_at: "2026-10-18T00:00:00+00:00",
  updated_at: "2026-10-18T00:00:00+00:00",
};
const RUN: CopilotRun = {
  id: "run-1",
  conversation_id: "conversation-1",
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
  started_at: "2026-10-18T00:00:00+00:00",
  finished_at: "2026-10-18T00:00:00+00:00",
  updated_at: "2026-10-18T00:00:00+00:00",
};
const clients: QueryClient[] = [];
function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <AskPage />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [
      { tenant_id: "tenant-a", label: "Alpha" },
      { tenant_id: "tenant-b", label: "Beta" },
    ],
    active_tenant_context: "tenant-a",
  });
  window.history.replaceState({}, "", "/app/ask");
  streamFixture.events = [];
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
  vi.spyOn(copilotApi, "conversation").mockImplementation(async (id) => ({
    conversation: {
      ...CONVERSATION,
      id,
      title: id === "conversation-2" ? "Second conversation" : CONVERSATION.title,
    },
    messages: [],
  }));
  vi.spyOn(copilotApi, "run").mockResolvedValue({ run: RUN });
  vi.spyOn(copilotApi, "createConversation").mockResolvedValue({ conversation: CONVERSATION });
  vi.spyOn(copilotApi, "startRun").mockResolvedValue({ run: RUN });
  vi.spyOn(copilotApi, "approveProposal").mockResolvedValue({ run_id: RUN.id });
});
afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
  vi.restoreAllMocks();
  clearWorkspace();
});

describe("Copilot journeys", () => {
  it("prefills a guided question without sending or creating a conversation", async () => {
    window.history.replaceState({}, "", "/app/ask?prompt=Review%20my%20tax%20profile");
    mount();
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue(
      "Review my tax profile",
    );
    expect(copilotApi.createConversation).not.toHaveBeenCalled();
    expect(copilotApi.startRun).not.toHaveBeenCalled();
    await screen.findByRole("combobox", { name: "AI model" });
  });

  it("shows the record named in the address as a chip and sends it, keeping it in the thread's address", async () => {
    const id = "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f";
    window.history.replaceState({}, "", `/app/ask?context=invoice:${id}&label=INV-0007`);
    mount();
    const chip = screen.getByRole("group", { name: "Record in context" });
    expect(chip).toHaveTextContent("Invoice");
    expect(chip).toHaveTextContent("INV-0007");
    fireEvent.change(screen.getByRole("textbox", { name: "Message Copilot" }), {
      target: { value: "Why is this overdue?" },
    });
    await waitFor(() => expect(screen.getByRole("button", { name: "Send message" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).toMatchObject({
      context_refs: [{ kind: "invoice", id, label: "INV-0007" }],
    });
    // The thread's address carries the record on, so the chip is still there.
    await waitFor(() =>
      expect(window.location.search).toBe(
        `?conversation=conversation-1&context=invoice%3A${id}&label=INV-0007`,
      ),
    );
    expect(screen.getByRole("group", { name: "Record in context" })).toBeVisible();
  });

  it("drops the chip and its address once the person removes it", async () => {
    const id = "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f";
    window.history.replaceState({}, "", `/app/ask?context=bill:${id}&label=Harbour%20bill`);
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Remove Harbour bill from this message" }));
    expect(screen.queryByRole("group", { name: "Record in context" })).not.toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Message Copilot" }), {
      target: { value: "Hello" },
    });
    await waitFor(() => expect(screen.getByRole("button", { name: "Send message" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).not.toHaveProperty("context_refs");
    await waitFor(() => expect(window.location.search).toBe("?conversation=conversation-1"));
  });

  it("ignores an address that names no record Copilot can read", () => {
    window.history.replaceState({}, "", "/app/ask?context=media:abc&label=A%20file");
    mount();
    expect(screen.queryByRole("group", { name: "Record in context" })).not.toBeInTheDocument();
  });

  it("opens the exact history conversation and reacts to same-path navigation", async () => {
    window.history.replaceState({}, "", "/app/ask?conversation=conversation-1");
    mount();
    await screen.findByRole("heading", { name: "First conversation" });
    act(() => navigate("/app/ask?conversation=conversation-2"));
    await screen.findByRole("heading", { name: "Second conversation" });
    expect(copilotApi.conversation).toHaveBeenLastCalledWith("conversation-2", expect.anything());
    act(() => navigate("/app/ask"));
    expect(screen.getByRole("heading", { name: "What can I help with?" })).toBeVisible();
    expect(window.location.search).toBe("");
  });

  it("keeps a failed draft and retries the accepted conversation with the same run identity", async () => {
    vi.mocked(copilotApi.startRun).mockRejectedValueOnce(new Error("Connection interrupted"));
    mount();
    const input = screen.getByRole("textbox", { name: "Message Copilot" });
    fireEvent.change(input, { target: { value: "Explain the overdue invoice" } });
    await waitFor(() => expect(screen.getByRole("button", { name: "Send message" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await screen.findByText("Connection interrupted");
    expect(input).toHaveValue("Explain the overdue invoice");
    const firstBody = vi.mocked(copilotApi.startRun).mock.calls[0]?.[1];
    await waitFor(() => expect(screen.getByRole("button", { name: "Send message" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledTimes(2));
    expect(copilotApi.createConversation).toHaveBeenCalledOnce();
    expect(vi.mocked(copilotApi.startRun).mock.calls[1]?.[1].idempotency_key).toBe(
      firstBody?.idempotency_key,
    );
    await waitFor(() => expect(window.location.search).toBe("?conversation=conversation-1"));
  });

  it("does not deliver a pending tenant-A draft after the workspace changes", async () => {
    let finishCreate!: (value: { conversation: CopilotConversation }) => void;
    vi.mocked(copilotApi.createConversation).mockImplementation(
      () =>
        new Promise((resolve) => {
          finishCreate = resolve;
        }),
    );
    mount();
    fireEvent.change(screen.getByRole("textbox", { name: "Message Copilot" }), {
      target: { value: "Private draft for Alpha" },
    });
    await waitFor(() => expect(screen.getByRole("button", { name: "Send message" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(copilotApi.createConversation).toHaveBeenCalledOnce());
    act(() => selectWorkspace("tenant-b"));
    await act(async () => {
      finishCreate({ conversation: CONVERSATION });
    });
    expect(copilotApi.startRun).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue("");
  });

  it("opens proposal details for review without approving from the chat summary", async () => {
    window.history.replaceState({}, "", "/app/ask?conversation=conversation-1");
    vi.mocked(copilotApi.conversation).mockResolvedValue({
      conversation: CONVERSATION,
      messages: [
        {
          id: "message-1",
          conversation_id: CONVERSATION.id,
          run_id: RUN.id,
          role: "user",
          content: "Prepare a change",
          context_refs: [],
          attachment_ids: [],
          model_id: null,
          created_at: RUN.started_at,
        },
      ],
    });
    vi.mocked(copilotApi.run).mockResolvedValue({
      run: { ...RUN, mode: "act", status: "awaiting_approval", finished_at: null },
    });
    streamFixture.events = [
      {
        sequence: 1,
        event_type: "run.awaiting_approval",
        data: { proposal_id: "proposal-1", payload: { amount: "45.0000" } },
      },
    ];
    mount();
    fireEvent.click(await screen.findByRole("button", { name: "Review proposed change" }));
    expect(window.location.pathname).toBe("/app/ask/proposal");
    expect(window.location.search).toBe("?run=run-1");
    expect(copilotApi.approveProposal).not.toHaveBeenCalled();
  });
});
