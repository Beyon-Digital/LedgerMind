import { describe, expect, it } from "vitest";
import { pendingProposalId, streamedText, toSteps, toThread, toolTitle } from "./thread-model";

const base: Parameters<typeof toThread>[0] = {
  messages: [],
  liveRunId: "run-1",
  runStatus: "running",
  runError: null,
  streamEvents: [],
  streamTerminal: false,
  running: true,
};

const message = (over: Record<string, unknown> = {}) => ({
  id: "m-1",
  conversation_id: "conversation-1",
  run_id: "run-1",
  role: "user" as const,
  content: "Read this" as unknown,
  context_refs: [] as unknown,
  attachment_ids: [] as unknown,
  model_id: null,
  created_at: "2026-10-18T00:00:00+00:00",
  ...over,
});

const delta = (sequence: number, text: string, turn?: number) => ({
  sequence,
  event_type: "message.delta",
  data: turn === undefined ? { delta: text } : { delta: text, turn },
});

const tool = (sequence: number, type: string, id: string, extra: Record<string, unknown> = {}) => ({
  sequence,
  event_type: type,
  data: { tool_call_id: id, name: "reporting.trial_balance", ...extra },
});

const answer = (entries: ReturnType<typeof toThread>) => {
  const last = entries[entries.length - 1];
  if (last?.kind !== "assistant") throw new Error("expected an assistant entry");
  return last;
};

describe("Copilot outcome rendering", () => {
  it("keeps a streamed answer visible when only a tool receipt is durable", () => {
    const entries = toThread({
      ...base,
      messages: [message({ id: "tool-1", role: "tool", content: {} })],
      streamEvents: [
        { sequence: 1, event_type: "message.delta", data: { text: "Your records show" } },
      ],
    });
    expect(entries).toHaveLength(1);
    expect(answer(entries)).toMatchObject({ text: "Your records show", state: "streaming" });
  });

  it("never turns a failed, refused or unconfirmed tool into a completed tool", () => {
    const steps = toSteps(
      [
        tool(1, "tool.started", "a"),
        tool(2, "tool.failed", "a"),
        tool(3, "tool.started", "b"),
        tool(4, "tool.started", "c"),
        tool(5, "tool.completed", "c", { status: "failed" }),
        tool(6, "tool.denied", "d"),
        tool(7, "tool.completed", "e", { status: "denied" }),
        tool(8, "tool.completed", "f", { status: "completed" }),
      ],
      "run-1",
      true,
    );
    expect(steps.map((step) => step.status)).toEqual([
      "error",
      "error",
      "error",
      "denied",
      "denied",
      "done",
    ]);
    expect(steps[1]?.note).toContain("not confirmed");
  });

  it("shows a refused call as not allowed and a held one as waiting, while the run is live", () => {
    const steps = toSteps(
      [
        tool(1, "tool.denied", "a"),
        tool(2, "tool.started", "b"),
        tool(3, "tool.approval_required", "b", { proposal_id: "p-1" }),
        tool(4, "tool.started", "c"),
      ],
      "run-1",
      false,
    );
    expect(steps.map((step) => step.statusWords)).toEqual([
      "Not allowed",
      "Waiting for your review",
      "Running",
    ]);
  });

  it("reads a tool's name in words and keeps the operation for the detail", () => {
    expect(toolTitle("reporting.overview")).toBe("Financial overview");
    expect(toolTitle("ap.draft_bill")).toBe("Draft bill");
    expect(toolTitle("web_search")).toBe("Web search");
    expect(toolTitle("web_fetch")).toBe("Web page");
    expect(toolTitle("current_datetime")).toBe("Today's date");
    expect(toSteps([tool(1, "tool.started", "a")], "run-1", false)[0]).toMatchObject({
      title: "Trial balance",
      operation: "reporting.trial_balance",
    });
  });

  it("does not claim financial rollback merely because a run was cancelled", () => {
    const { text, state } = answer(
      toThread({ ...base, runStatus: "cancelled", running: false, streamTerminal: true }),
    );
    expect(state).toBe("stopped");
    expect(text).toContain("recorded outcome");
    expect(text).not.toMatch(/nothing (was )?(written|posted)|before it changed anything/i);
  });
});

describe("a pending proposal", () => {
  const asked = { sequence: 1, event_type: "run.awaiting_approval", data: { proposal_id: "p-1" } };

  it("is the first one without a decision on the stream", () => {
    expect(pendingProposalId([asked])).toBe("p-1");
    for (const outcome of ["approved", "rejected", "expired", "executed"]) {
      expect(
        pendingProposalId([
          asked,
          { sequence: 2, event_type: `proposal.${outcome}`, data: { proposal_id: "p-1" } },
        ]),
      ).toBeNull();
    }
  });
});

describe("Streamed answer text", () => {
  it("joins the deltas of a single turn in order", () => {
    expect(
      streamedText([delta(2, "Your ", 1), delta(3, "books ", 1), delta(4, "balance.", 1)]),
    ).toBe("Your books balance.");
  });

  it("hides the text of an earlier turn once a later turn starts", () => {
    const events = [
      delta(2, "Let me check ", 1),
      delta(3, "the books.", 1),
      { sequence: 4, event_type: "tool.started", data: { name: "trial_balance" } },
      delta(5, "They ", 2),
      delta(6, "balance.", 2),
    ];
    expect(streamedText(events.slice(0, 3))).toBe("Let me check the books.");
    expect(streamedText(events)).toBe("They balance.");
  });

  it("still joins deltas that carry no turn", () => {
    expect(streamedText([delta(2, "Hel"), delta(3, "lo")])).toBe("Hello");
    expect(
      streamedText([{ sequence: 2, event_type: "message.delta", data: { text: "Hello" } }]),
    ).toBe("Hello");
  });

  it("counts a missing turn as turn 0", () => {
    expect(streamedText([delta(2, "old ", undefined), delta(3, "new", 1)])).toBe("new");
  });

  it("ignores events that are not deltas", () => {
    expect(
      streamedText([
        { sequence: 1, event_type: "run.started", data: { mode: "ask" } },
        delta(2, "Hi", 1),
      ]),
    ).toBe("Hi");
  });

  it("lets cancelled and failed runs override the streamed text", () => {
    const streamEvents = [delta(2, "Partial answer", 1)];
    expect(answer(toThread({ ...base, streamEvents }))).toMatchObject({
      text: "Partial answer",
      state: "streaming",
    });
    const over = { ...base, streamEvents, running: false, streamTerminal: true };
    const stopped = answer(toThread({ ...over, runStatus: "cancelled" }));
    expect(stopped.text).toContain("Response stopped");
    expect(stopped.text).not.toContain("Partial answer");
    const failed = answer(
      toThread({
        ...over,
        runStatus: "failed",
        runError: { code: "provider_timeout", message: "provider timed out" },
      }),
    );
    expect(failed.text).toContain("took too long to answer");
    expect(failed.text).not.toContain("Partial answer");
  });
});

describe("No-provider stop", () => {
  it("renders the server's location detail verbatim", () => {
    const detail =
      "No AI provider is configured. A platform administrator sets one in the admin console under AI providers.";
    const failed = answer(
      toThread({
        ...base,
        runStatus: "failed",
        runError: { code: "model_not_configured", message: detail },
        running: false,
        streamTerminal: true,
      }),
    );
    expect(failed.text).toBe(`Copilot couldn't finish this response. ${detail}`);
    expect(failed.state).toBe("failed");
  });
});

describe("a sent message shows what it carried", () => {
  const sent = message({
    context_refs: [{ kind: "party", id: "11111111-aaaa", label: "Harbour Supplies" }],
    attachment_ids: ["media-1", "media-2"],
  });

  it("lists each attached file by name and size, and the records it referenced", () => {
    const entries = toThread({
      ...base,
      messages: [sent],
      attachmentNames: new Map([["media-1", { name: "bill.pdf", sizeBytes: 2048 }]]),
    });
    expect(entries[0]).toMatchObject({
      kind: "user",
      referenced: "Harbour Supplies",
      files: [
        { id: "media-1", name: "bill.pdf", sizeBytes: 2048 },
        // A file this browser never saw is still shown, under a generic name.
        { id: "media-2", name: "Attached file" },
      ],
    });
  });

  it("keeps a message that carries only a file", () => {
    const entries = toThread({
      ...base,
      liveRunId: null,
      messages: [message({ content: "", attachment_ids: ["media-1"] })],
    });
    expect(entries).toHaveLength(1);
  });
});

describe("a conversation an automatic run started", () => {
  const started = (kind: string) =>
    toThread({
      ...base,
      liveRunId: null,
      messages: [
        message({
          content: {
            type: "trigger",
            kind,
            text: "A document was uploaded and read. Propose exactly one ap.draft_bill for it.",
          },
        }),
      ],
    });

  it("names each kind of trigger, and still reads as automatic for one it does not know", () => {
    const text = (kind: string) => {
      const [entry] = started(kind);
      return entry?.kind === "system" ? entry.text : null;
    };
    expect(text("DOCUMENT_REGISTERED")).toBe("Started automatically: supplier bill uploaded");
    expect(text("BANK_IMPORT_COMMITTED")).toBe("Started automatically: bank import");
    expect(text("DAILY_SWEEP")).toBe("Started automatically: daily review");
    expect(text("SOMETHING_ELSE")).toBe("Started automatically");
  });
});

describe("proposals in the thread", () => {
  const call = (id: string) =>
    message({
      id: `call-${id}`,
      role: "assistant",
      content: { type: "tool_call", tool_call_id: id, name: "submit_journal_entry" },
    });
  const proposal = (id: string, callId: string) => ({
    id,
    run_id: "run-1",
    tool_call_id: callId,
    tool: "submit_journal_entry",
    status: "rejected",
    preview: null,
    resolved_at: null,
    expires_at: null,
    created_at: "2026-10-18T00:00:00+00:00",
  });
  const kinds = (entries: ReturnType<typeof toThread>) =>
    entries.map((entry) =>
      entry.kind === "proposal" ? `proposal:${entry.proposal.id}` : entry.kind,
    );

  it("puts each proposal where its tool call was made, among the messages", () => {
    const entries = toThread({
      ...base,
      liveRunId: null,
      running: false,
      messages: [
        message({ id: "q" }),
        call("tc-1"),
        message({ id: "r", role: "assistant", content: "Rejected, so nothing changed." }),
        call("tc-2"),
      ],
      proposals: [proposal("p-1", "tc-1"), proposal("p-2", "tc-2")],
    });
    expect(kinds(entries)).toEqual(["user", "proposal:p-1", "assistant", "proposal:p-2"]);
  });

  it("leaves out the proposal the page is already showing with its buttons", () => {
    const entries = toThread({
      ...base,
      liveRunId: null,
      running: false,
      messages: [message({ id: "q" }), call("tc-1")],
      proposals: [proposal("p-1", "tc-1")],
      hiddenProposalId: "p-1",
    });
    expect(kinds(entries)).toEqual(["user"]);
  });

  it("shows no proposal for a tool call it has no proposal for", () => {
    const entries = toThread({
      ...base,
      liveRunId: null,
      running: false,
      messages: [message({ id: "q" }), call("tc-9")],
    });
    expect(kinds(entries)).toEqual(["user"]);
  });
});
