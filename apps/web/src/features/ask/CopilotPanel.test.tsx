import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { copilotApi, type CopilotConversation, type CopilotRun } from "../../lib/copilot-api";
import {
  clearWorkspace,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../../lib/active-workspace";
import { CopilotPanel, type CopilotPanelProps } from "./CopilotPanel";
import { addDocument } from "./addDocument";

vi.mock("../../lib/finance", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/finance")>()),
  usePrimaryBook: () => ({ data: "book-1" }),
}));
vi.mock("./addDocument", () => ({ addDocument: vi.fn() }));
vi.mock("../../lib/copilot-events", () => ({
  subscribeRunEvents: vi.fn(async () => undefined),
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
function mount(
  variant: "page" | "docked",
  onConversationStarted: (id: string) => void = () => undefined,
  conversationId: string | null = null,
  extra: Partial<CopilotPanelProps> = {},
) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <CopilotPanel
        tenant="tenant-a"
        conversationId={conversationId}
        variant={variant}
        onConversationStarted={onConversationStarted}
        {...extra}
      />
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
  window.history.replaceState({}, "", "/app/tasks");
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
    messages: [],
  });
  vi.spyOn(copilotApi, "run").mockResolvedValue({ run: RUN });
  vi.spyOn(copilotApi, "createConversation").mockResolvedValue({ conversation: CONVERSATION });
  vi.spyOn(copilotApi, "startRun").mockResolvedValue({ run: RUN });
  // The document trigger cannot be read unless a test says otherwise.
  vi.spyOn(copilotApi, "capabilities").mockResolvedValue({
    domains: [],
    document_trigger_active: null,
  });
});
afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
  vi.restoreAllMocks();
  vi.mocked(addDocument).mockReset();
  clearWorkspace();
});

async function send(text: string) {
  fireEvent.change(screen.getByRole("textbox", { name: "Message Copilot" }), {
    target: { value: text },
  });
  await waitFor(() => expect(screen.getByRole("button", { name: "Send message" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "Send message" }));
}

describe("the docked variant", () => {
  it("shows a compact welcome with the starters, and no page heading or thread link", async () => {
    mount("docked");
    expect(screen.getByRole("heading", { name: "What can I help with?" })).toBeVisible();
    expect(screen.getByRole("group", { name: "Suggested prompts" })).toBeVisible();
    expect(screen.queryByText("Your financial thinking partner")).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /New chat/ })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /Who owes me money\?/ }));
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue(
      "Who owes me money right now? Show overdue invoices and their source records.",
    );
  });

  it("hands the new thread to its host instead of moving the address", async () => {
    const started = vi.fn();
    mount("docked", started);
    await send("Explain the overdue invoice");
    await waitFor(() => expect(started).toHaveBeenCalledWith("conversation-1"));
    expect(window.location.pathname).toBe("/app/tasks");
    expect(window.location.search).toBe("");
  });

  it("omits the thread heading when it shows an existing thread, which the dock's header replaces", async () => {
    mount("docked", () => undefined, "conversation-1");
    await waitFor(() => expect(copilotApi.conversation).toHaveBeenCalled());
    expect(screen.queryByRole("heading", { name: "First conversation" })).not.toBeInTheDocument();
  });

  it("does not deliver a pending draft after the workspace changes", async () => {
    let finishCreate!: (value: { conversation: CopilotConversation }) => void;
    vi.mocked(copilotApi.createConversation).mockImplementation(
      () =>
        new Promise((resolve) => {
          finishCreate = resolve;
        }),
    );
    const started = vi.fn();
    mount("docked", started);
    await send("Private draft for Alpha");
    await waitFor(() => expect(copilotApi.createConversation).toHaveBeenCalledOnce());
    act(() => selectWorkspace("tenant-b"));
    await act(async () => {
      finishCreate({ conversation: CONVERSATION });
    });
    expect(copilotApi.startRun).not.toHaveBeenCalled();
    expect(started).not.toHaveBeenCalled();
  });
});

describe("the record in context", () => {
  const INVOICE = {
    kind: "invoice",
    id: "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f",
    label: "INV-0007",
  } as const;

  it("shows the record as a removable chip and sends it with the message", async () => {
    mount("docked", () => undefined, null, { context: INVOICE });
    const chip = screen.getByRole("group", { name: "Record in context" });
    expect(chip).toHaveTextContent("Invoice");
    expect(chip).toHaveTextContent("INV-0007");
    await send("Why is this overdue?");
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).toMatchObject({
      message: "Why is this overdue?",
      context_refs: [{ kind: "invoice", id: INVOICE.id, label: "INV-0007" }],
    });
  });

  it("tells its host when the person removes the chip", async () => {
    const removed = vi.fn();
    mount("docked", () => undefined, null, { context: INVOICE, onRemoveContext: removed });
    await userEvent.click(
      screen.getByRole("button", { name: "Remove INV-0007 from this message" }),
    );
    expect(removed).toHaveBeenCalledOnce();
  });

  it("sends no reference and shows no chip when no record is open", async () => {
    mount("docked");
    expect(screen.queryByRole("group", { name: "Record in context" })).not.toBeInTheDocument();
    await send("Hello");
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).not.toHaveProperty("context_refs");
  });

  it("says what to do when the server could not open the record, and keeps the message", async () => {
    vi.mocked(copilotApi.startRun).mockRejectedValue(new Error("context not found"));
    mount("docked", () => undefined, null, { context: INVOICE });
    await send("Why is this overdue?");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Copilot could not open the record you have in context. Remove it from the message to send without it.",
    );
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue(
      "Why is this overdue?",
    );
  });
});

describe("the page variant", () => {
  it("keeps its thread heading and its New chat link", async () => {
    mount("page", () => undefined, "conversation-1");
    expect(await screen.findByRole("heading", { name: "First conversation" })).toBeVisible();
    expect(screen.getByRole("link", { name: /New chat/ })).toHaveAttribute("href", "/app/ask");
  });
});

describe("Add a document from the composer", () => {
  const bill = new File(["%PDF-1.7"], "harbour-bill.pdf", { type: "application/pdf" });

  async function choose(file: File) {
    await userEvent.upload(screen.getByLabelText("Choose a document to add"), file);
  }

  it("registers the document, attaches it in Act mode with a drafted request, and starts no run", async () => {
    vi.mocked(addDocument).mockResolvedValue({
      media: { id: "media-1", original_filename: "harbour-bill.pdf" },
      evidenceId: "evidence-1",
    } as Awaited<ReturnType<typeof addDocument>>);
    mount("docked");
    await choose(bill);
    expect(addDocument).toHaveBeenCalledWith(bill, "book-1");
    const chips = await screen.findByLabelText("Attached files");
    expect(chips).toHaveTextContent("harbour-bill.pdf");
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue(
      "Read this document and prepare the entry for my review.",
    );
    expect(screen.getByRole("combobox", { name: "Copilot mode" })).toHaveValue("act");
    // The person decides to send: nothing was started on their behalf.
    expect(copilotApi.createConversation).not.toHaveBeenCalled();
    expect(copilotApi.startRun).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).toMatchObject({
      message: "Read this document and prepare the entry for my review.",
      mode: "act",
      attachment_ids: ["media-1"],
    });
  });

  const added = (queued = true) =>
    vi.mocked(addDocument).mockResolvedValue({
      media: { id: "media-1", original_filename: "harbour-bill.pdf" },
      evidenceId: "evidence-1",
      queued,
    } as Awaited<ReturnType<typeof addDocument>>);

  it("starts nothing and says the document is with Copilot when the document trigger takes it", async () => {
    added();
    vi.mocked(copilotApi.capabilities).mockResolvedValue({
      domains: [],
      document_trigger_active: true,
    });
    mount("docked");
    await choose(bill);
    await waitFor(() =>
      expect(
        screen.getByText(
          "The document is with Copilot. It will appear in Needs you when it is ready.",
        ),
      ).toBeVisible(),
    );
    expect(copilotApi.createConversation).not.toHaveBeenCalled();
    expect(copilotApi.startRun).not.toHaveBeenCalled();
    expect(screen.queryByLabelText("Attached files")).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue("");
  });

  it("starts its own run when the trigger is on but the extraction it waits for was not queued", async () => {
    added(false);
    vi.mocked(copilotApi.capabilities).mockResolvedValue({
      domains: [],
      document_trigger_active: true,
    });
    mount("docked");
    await choose(bill);
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).toMatchObject({
      mode: "act",
      profile: "agent.ap_specialist",
      attachment_ids: ["media-1"],
    });
    expect(
      screen.queryByText(
        "The document is with Copilot. It will appear in Needs you when it is ready.",
      ),
    ).not.toBeInTheDocument();
  });

  it("starts an Act run under the payables profile with the document attached when no trigger takes it", async () => {
    added();
    vi.mocked(copilotApi.capabilities).mockResolvedValue({
      domains: [],
      document_trigger_active: false,
    });
    const started = vi.fn();
    mount("docked", started, null, {
      context: { kind: "invoice", id: "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f", label: "INV-0007" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Message Copilot" }), {
      target: { value: "A question I have not sent" },
    });
    await choose(bill);
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    const body = vi.mocked(copilotApi.startRun).mock.calls[0]?.[1];
    expect(body).toMatchObject({
      message: "Read this document and prepare the entry for my review.",
      mode: "act",
      profile: "agent.ap_specialist",
      attachment_ids: ["media-1"],
    });
    // The record in context is about something else: the document run carries none.
    expect(body).not.toHaveProperty("context_refs");
    await waitFor(() => expect(started).toHaveBeenCalledWith("conversation-1"));
    // What the person had typed is theirs and stays.
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue(
      "A question I have not sent",
    );
  });

  it("leaves the document attached and the request drafted when the run cannot start", async () => {
    added();
    vi.mocked(copilotApi.capabilities).mockResolvedValue({
      domains: [],
      document_trigger_active: false,
    });
    vi.mocked(copilotApi.startRun).mockRejectedValueOnce(new Error("The model is busy."));
    mount("docked");
    await choose(bill);
    expect(await screen.findByRole("alert")).toHaveTextContent("The model is busy.");
    expect(screen.getByLabelText("Attached files")).toHaveTextContent("harbour-bill.pdf");
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue(
      "Read this document and prepare the entry for my review.",
    );
    expect(screen.getByRole("combobox", { name: "Copilot mode" })).toHaveValue("act");
    // Sending it again keeps the profile that lets the run draft a bill.
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledTimes(2));
    expect(vi.mocked(copilotApi.startRun).mock.calls[1]?.[1]).toMatchObject({
      mode: "act",
      profile: "agent.ap_specialist",
      attachment_ids: ["media-1"],
    });
  });

  it("keeps what the person already typed", async () => {
    vi.mocked(addDocument).mockResolvedValue({
      media: { id: "media-1", original_filename: null },
      evidenceId: "evidence-1",
    } as Awaited<ReturnType<typeof addDocument>>);
    mount("docked");
    fireEvent.change(screen.getByRole("textbox", { name: "Message Copilot" }), {
      target: { value: "This is the March bill from Harbour" },
    });
    await choose(bill);
    await screen.findByLabelText("Attached files");
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue(
      "This is the March bill from Harbour",
    );
    expect(screen.getByLabelText("Attached files")).toHaveTextContent("harbour-bill.pdf");
  });

  it("says what failed and attaches nothing", async () => {
    vi.mocked(addDocument).mockRejectedValue(new Error("The vault is full."));
    mount("docked");
    await choose(bill);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The document could not be added. The vault is full.",
    );
    expect(screen.queryByLabelText("Attached files")).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue("");
  });
});
