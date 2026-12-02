import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { copilotApi, type CopilotConversation, type CopilotRun } from "../../lib/copilot-api";
import {
  clearWorkspace,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../../lib/active-workspace";
import { readMode, saveMode } from "./chatMode";
import { CopilotPanel, type CopilotPanelProps } from "./CopilotPanel";
import { addDocument } from "./addDocument";
import { accountingApi } from "../../lib/accounting-api";
import * as apiClient from "@finops/api-client";

vi.mock("../../lib/finance", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/finance")>()),
  usePrimaryBook: () => ({ data: "book-1" }),
}));
vi.mock("./addDocument", () => ({ addDocument: vi.fn() }));
vi.mock("@finops/api-client", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@finops/api-client")>()),
  rawUpload: vi.fn(),
}));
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

describe("proposals stay in the chat", () => {
  const PREVIEW = {
    version: 2,
    headline: "Post a journal of 25.0000 USD dated 2026-06-15",
    amount: "25.0000",
    currency: "USD",
    changes: [],
    accounts: {
      kind: "touched",
      lines: [
        { number: "1000", name: "Cash", debit: "25.0000", credit: "0.0000", tax_role: null },
        { number: "4000", name: "Sales", debit: "0.0000", credit: "25.0000", tax_role: null },
      ],
      total_debit: "25.0000",
      total_credit: "25.0000",
      more: null,
    },
    tax: { kind: "none", reason: "No tax is recorded on this journal." },
    lines: [],
    model_text: [],
    undo: "A person can undo it by posting a reversing journal.",
  };
  const withProposal = (status: string, resolvedAt: string | null = "2026-10-18T01:00:00Z") =>
    vi.mocked(copilotApi.conversation).mockResolvedValue({
      conversation: CONVERSATION,
      messages: [
        {
          id: "m-1",
          conversation_id: "conversation-1",
          run_id: "run-1",
          role: "user",
          content: "Record the sale",
          context_refs: [],
          attachment_ids: [],
          model_id: null,
          created_at: RUN.started_at,
        },
        {
          id: "m-2",
          conversation_id: "conversation-1",
          run_id: "run-1",
          role: "assistant",
          content: { type: "tool_call", tool_call_id: "tc-1", name: "submit_journal_entry" },
          context_refs: [],
          attachment_ids: [],
          model_id: null,
          created_at: RUN.started_at,
        },
      ],
      proposals: [
        {
          id: "p-1",
          run_id: "run-1",
          tool_call_id: "tc-1",
          tool: "submit_journal_entry",
          status,
          preview: PREVIEW,
          resolved_at: resolvedAt,
          expires_at: null,
          created_at: RUN.started_at,
        },
      ],
    });

  it("keeps a decided proposal in the thread, in words, with how it ended", async () => {
    withProposal("rejected");
    mount("docked", () => undefined, "conversation-1");
    const card = await screen.findByRole("region", { name: "Proposed change, Rejected" });
    expect(card).toHaveTextContent("Post a journal of 25.0000 USD dated 2026-06-15");
    expect(card).toHaveTextContent("1000 Cash");
    expect(card).toHaveTextContent("Credit 25.0000");
    expect(card).toHaveTextContent("Rejected");
    expect(within(card).getByRole("link", { name: "View" })).toHaveAttribute(
      "href",
      "/app/ask/proposal?run=run-1",
    );
    // The earlier user message stays above it.
    const feed = screen.getByRole("feed", { name: "Conversation" });
    expect(feed.textContent?.indexOf("Record the sale")).toBeLessThan(
      feed.textContent?.indexOf("Post a journal") ?? -1,
    );
  });

  it("says a proposal was applied once it ran", async () => {
    withProposal("executed");
    mount("docked", () => undefined, "conversation-1");
    expect(await screen.findByRole("region", { name: "Proposed change, Applied" })).toBeVisible();
  });

  it("shows a proposal waiting for a review it was not asked for in this session as such", async () => {
    withProposal("pending", null);
    mount("docked", () => undefined, "conversation-1");
    const card = await screen.findByRole("region", { name: "Proposed change, Waiting for review" });
    expect(within(card).getByRole("link", { name: "Review" })).toBeVisible();
  });
});

describe("each chat keeps its mode", () => {
  const modeBox = () => screen.getByRole("combobox", { name: "Copilot mode" });
  const returning = (runId = "run-1") => {
    vi.mocked(copilotApi.conversation).mockResolvedValue({
      conversation: CONVERSATION,
      messages: [
        {
          id: "m-1",
          conversation_id: "conversation-1",
          run_id: runId,
          role: "user",
          content: "Prepare the rent entry",
          context_refs: [],
          attachment_ids: [],
          model_id: null,
          created_at: RUN.started_at,
        },
      ],
    });
    vi.mocked(copilotApi.run).mockResolvedValue({ run: { ...RUN, id: runId, mode: "act" } });
  };

  it("opens a returning chat in the mode its latest run used", async () => {
    returning();
    mount("docked", () => undefined, "conversation-1");
    await waitFor(() => expect(modeBox()).toHaveTextContent("Agent"));
  });

  it("keeps a mode picked since, until a newer run", async () => {
    saveMode("tenant-a", "conversation-1", { mode: "analyze", afterRun: "run-1" });
    returning();
    const first = mount("docked", () => undefined, "conversation-1");
    await waitFor(() => expect(copilotApi.run).toHaveBeenCalled());
    await waitFor(() => expect(modeBox()).toHaveTextContent("Analyze"));
    first.unmount();

    returning("run-2");
    mount("docked", () => undefined, "conversation-1");
    await waitFor(() => expect(modeBox()).toHaveTextContent("Agent"));
  });

  it("opens a new chat as the agent", async () => {
    mount("docked");
    expect(modeBox()).toHaveTextContent("Agent");
  });

  it("runs an Agent chat under the Copilot profile", async () => {
    mount("docked");
    await send("Add Acme Traders as a vendor");
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).toMatchObject({
      mode: "act",
      profile: "agent.copilot",
    });
  });

  it("remembers the mode of a new chat's first message under the chat", async () => {
    mount("docked");
    await send("Explain the overdue invoice");
    await waitFor(() =>
      expect(readMode("tenant-a", "conversation-1")).toEqual({ mode: "act", afterRun: "run-1" }),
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

  it("attaches the document in Act mode and leaves the message box to the person", async () => {
    vi.mocked(addDocument).mockResolvedValue({
      media: { id: "media-1", original_filename: "harbour-bill.pdf" },
      evidenceId: "evidence-1",
    } as Awaited<ReturnType<typeof addDocument>>);
    mount("docked");
    await choose(bill);
    expect(addDocument).toHaveBeenCalledWith(bill, "book-1");
    const chips = await screen.findByLabelText("Attached files");
    expect(chips).toHaveTextContent("harbour-bill.pdf");
    // Nothing is written into the box, and nothing is sent for the person.
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue("");
    expect(screen.getByRole("combobox", { name: "Copilot mode" })).toHaveTextContent("Agent");
    expect(copilotApi.createConversation).not.toHaveBeenCalled();
    expect(copilotApi.startRun).not.toHaveBeenCalled();
  });

  it("sends the person's own message with the document", async () => {
    vi.mocked(addDocument).mockResolvedValue({
      media: { id: "media-1", original_filename: "harbour-bill.pdf" },
      evidenceId: "evidence-1",
    } as Awaited<ReturnType<typeof addDocument>>);
    mount("docked");
    await choose(bill);
    await screen.findByLabelText("Attached files");
    fireEvent.change(screen.getByRole("textbox", { name: "Message Copilot" }), {
      target: { value: "This is March rent. Post it to Office rent, not Operating expenses." },
    });
    fireEvent.click(await screen.findByRole("button", { name: "Send message" }));
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).toMatchObject({
      message: "This is March rent. Post it to Office rent, not Operating expenses.",
      mode: "act",
      profile: "agent.ap_specialist",
      attachment_ids: ["media-1"],
    });
  });

  it("reads the document with a plain instruction only when the person wrote none", async () => {
    vi.mocked(addDocument).mockResolvedValue({
      media: { id: "media-1", original_filename: "harbour-bill.pdf" },
      evidenceId: "evidence-1",
    } as Awaited<ReturnType<typeof addDocument>>);
    mount("docked");
    await choose(bill);
    await screen.findByLabelText("Attached files");
    fireEvent.click(await screen.findByRole("button", { name: "Send message" }));
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).toMatchObject({
      message: "Read this document and prepare the entry for my review.",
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

  it("sends nothing by itself when the trigger is on but the extraction it waits for was not queued", async () => {
    added(false);
    vi.mocked(copilotApi.capabilities).mockResolvedValue({
      domains: [],
      document_trigger_active: true,
    });
    mount("docked");
    await choose(bill);
    expect(await screen.findByLabelText("Attached files")).toHaveTextContent("harbour-bill.pdf");
    expect(copilotApi.startRun).not.toHaveBeenCalled();
    expect(
      screen.queryByText(
        "The document is with Copilot. It will appear in Needs you when it is ready.",
      ),
    ).not.toBeInTheDocument();
  });

  it("keeps the record in context and what was typed, and sends nothing for a document", async () => {
    added();
    vi.mocked(copilotApi.capabilities).mockResolvedValue({
      domains: [],
      document_trigger_active: false,
    });
    mount("docked", () => undefined, null, {
      context: { kind: "invoice", id: "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f", label: "INV-0007" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Message Copilot" }), {
      target: { value: "A question I have not sent" },
    });
    await choose(bill);
    await screen.findByLabelText("Attached files");
    expect(copilotApi.startRun).not.toHaveBeenCalled();
    expect(screen.getByRole("group", { name: "Record in context" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveValue(
      "A question I have not sent",
    );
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

describe("Attach files and reference records", () => {
  const stored = (id: string, name: string, size = 2048) => ({
    id,
    bucket: "b",
    object_key: name,
    content_type: "application/pdf",
    size_bytes: size,
    checksum_sha256: "x",
    original_filename: name,
    created_at: "2026-10-18T00:00:00+00:00",
  });

  afterEach(() => vi.mocked(apiClient.rawUpload).mockReset());

  it("refuses an image before uploading it when the model cannot read images, and says why", async () => {
    mount("docked");
    await waitFor(() => expect(copilotApi.models).toHaveBeenCalled());
    const photo = new File(["x"], "receipt.png", { type: "image/png" });
    await userEvent.upload(screen.getByLabelText("Choose files to attach"), photo, {
      applyAccept: false,
    });
    expect(
      await screen.findByText(/receipt\.png is an image and the selected model cannot read images/),
    ).toBeVisible();
    expect(apiClient.rawUpload).not.toHaveBeenCalled();
    expect(screen.queryByLabelText("Attached files")).not.toBeInTheDocument();
  });

  it("attaches a PDF and shows its size on the chip", async () => {
    vi.mocked(apiClient.rawUpload).mockResolvedValue(stored("media-9", "bill.pdf", 340 * 1024));
    mount("docked");
    await userEvent.upload(
      screen.getByLabelText("Choose files to attach"),
      new File(["%PDF"], "bill.pdf", { type: "application/pdf" }),
    );
    const chips = await screen.findByLabelText("Attached files");
    expect(chips).toHaveTextContent("bill.pdf");
    expect(chips).toHaveTextContent("340 KB");
  });

  it("keeps the files that were accepted and reports the ones that were not", async () => {
    vi.mocked(apiClient.rawUpload).mockResolvedValue(stored("media-9", "bill.pdf"));
    mount("docked");
    await userEvent.upload(
      screen.getByLabelText("Choose files to attach"),
      [
        new File(["%PDF"], "bill.pdf", { type: "application/pdf" }),
        new File(["MZ"], "run.exe", { type: "application/octet-stream" }),
      ],
      { applyAccept: false },
    );
    expect(await screen.findByText(/run\.exe is not a PDF, image, CSV/)).toBeVisible();
    expect(apiClient.rawUpload).toHaveBeenCalledTimes(1);
    expect(await screen.findByLabelText("Attached files")).toHaveTextContent("bill.pdf");
  });

  it("sends a referenced record with the message and clears it afterwards", async () => {
    vi.spyOn(accountingApi, "contacts").mockResolvedValue({
      contacts: [
        {
          id: "c-1",
          kind: "VENDOR",
          name: "Harbour Supplies",
          email: "ap@harbour.example",
          notes: "",
          is_active: true,
          party_id: "11111111-1111-4111-8111-111111111111",
        },
      ],
    } as Awaited<ReturnType<typeof accountingApi.contacts>>);
    mount("docked");
    await userEvent.click(screen.getByRole("button", { name: "Reference a record" }));
    await userEvent.click(await screen.findByRole("option", { name: /Harbour Supplies/ }));
    const chips = await screen.findByLabelText("Referenced records");
    expect(chips).toHaveTextContent("Harbour Supplies");
    await send("What do we owe them?");
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).toMatchObject({
      context_refs: [
        {
          kind: "party",
          id: "11111111-1111-4111-8111-111111111111",
          label: "Harbour Supplies",
        },
      ],
    });
    await waitFor(() =>
      expect(screen.queryByLabelText("Referenced records")).not.toBeInTheDocument(),
    );
  });

  it("lets the person remove a reference before sending", async () => {
    vi.spyOn(accountingApi, "contacts").mockResolvedValue({
      contacts: [
        {
          id: "c-1",
          kind: "CUSTOMER",
          name: "Maple Cafe",
          notes: "",
          is_active: true,
          party_id: "22222222-2222-4222-8222-222222222222",
        },
      ],
    } as Awaited<ReturnType<typeof accountingApi.contacts>>);
    mount("docked");
    await userEvent.click(screen.getByRole("button", { name: "Reference a record" }));
    await userEvent.click(await screen.findByRole("option", { name: /Maple Cafe/ }));
    await userEvent.click(
      screen.getByRole("button", { name: /Remove Maple Cafe from this message/ }),
    );
    await send("Summarise this month");
    await waitFor(() => expect(copilotApi.startRun).toHaveBeenCalledOnce());
    expect(vi.mocked(copilotApi.startRun).mock.calls[0]?.[1]).not.toHaveProperty("context_refs");
  });
});
