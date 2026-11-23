import { describe, expect, it } from "vitest";
import { streamedText, toSnapshot } from "./aiux";

const base: Parameters<typeof toSnapshot>[0] = {
  conversationId: "conversation-1",
  title: "Conversation",
  messages: [],
  liveRunId: "run-1",
  runStatus: "running",
  runError: null,
  streamEvents: [],
  streamTerminal: false,
  running: true,
  pendingProposalId: null,
  pendingAttachments: [],
};

describe("Copilot outcome rendering", () => {
  it("keeps a streamed answer visible when only a tool receipt is durable", () => {
    const snapshot = toSnapshot({
      ...base,
      messages: [
        {
          id: "tool-1",
          conversation_id: "conversation-1",
          run_id: "run-1",
          role: "tool",
          content: {},
          context_refs: [],
          attachment_ids: [],
          model_id: null,
          created_at: "2026-10-18T00:00:00+00:00",
        },
      ],
      streamEvents: [
        { sequence: 1, event_type: "message.delta", data: { text: "Your records show" } },
      ],
    });
    expect(snapshot.messages?.flatMap((message) => message.parts ?? [])).toContainEqual({
      type: "markdown",
      id: "run-1-stream",
      markdown: "Your records show",
    });
  });
  it("never turns a failed or unconfirmed tool into a completed tool", () => {
    const snapshot = toSnapshot({
      ...base,
      streamTerminal: true,
      running: false,
      runStatus: "failed",
      streamEvents: [
        {
          sequence: 1,
          event_type: "tool.started",
          data: { name: "Read invoice", tool_call_id: "a" },
        },
        {
          sequence: 2,
          event_type: "tool.failed",
          data: { name: "Read invoice", tool_call_id: "a" },
        },
        { sequence: 3, event_type: "tool.started", data: { name: "Read bill", tool_call_id: "b" } },
      ],
    });
    expect(snapshot.tools?.map((tool) => tool.status)).toEqual(["failed", "failed"]);
    expect(snapshot.tools?.[1]?.error?.message).toContain("not confirmed");
  });
  it("does not claim financial rollback merely because a run was cancelled", () => {
    const snapshot = toSnapshot({
      ...base,
      runStatus: "cancelled",
      running: false,
      streamTerminal: true,
    });
    const text = snapshot.messages
      ?.flatMap((message) => message.parts ?? [])
      .filter((part) => part.type === "markdown")
      .map((part) => part.markdown)
      .join(" ");
    expect(text).toContain("recorded outcome");
    expect(text).not.toMatch(/nothing (was )?(written|posted)|before it changed anything/i);
  });
});

describe("Streamed answer text", () => {
  const delta = (sequence: number, text: string, turn?: number) => ({
    sequence,
    event_type: "message.delta",
    data: turn === undefined ? { delta: text } : { delta: text, turn },
  });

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
    const textOf = (snapshot: ReturnType<typeof toSnapshot>) =>
      snapshot.messages
        ?.flatMap((message) => message.parts ?? [])
        .filter((part) => part.type === "markdown")
        .map((part) => part.markdown)
        .join(" ");
    const running = toSnapshot({ ...base, streamEvents });
    expect(textOf(running)).toBe("Partial answer");
    expect(running.messages?.[0]?.status).toBe("streaming");

    const cancelled = toSnapshot({
      ...base,
      streamEvents,
      runStatus: "cancelled",
      running: false,
      streamTerminal: true,
    });
    expect(textOf(cancelled)).toContain("Response stopped");
    expect(textOf(cancelled)).not.toContain("Partial answer");

    const failed = toSnapshot({
      ...base,
      streamEvents,
      runStatus: "failed",
      runError: { message: "provider timed out" },
      running: false,
      streamTerminal: true,
    });
    expect(textOf(failed)).toContain("provider timed out");
    expect(textOf(failed)).not.toContain("Partial answer");
  });
});

describe("No-provider stop", () => {
  it("renders the server's location detail verbatim", () => {
    const detail =
      "No AI provider is configured. A platform administrator sets one in the admin console under AI providers.";
    const failed = toSnapshot({
      ...base,
      runStatus: "failed",
      runError: { code: "model_not_configured", message: detail },
      running: false,
      streamTerminal: true,
    });
    const markdown = failed.messages
      ?.flatMap((message) => message.parts ?? [])
      .filter((part) => part.type === "markdown")
      .map((part) => part.markdown);
    expect(markdown).toEqual([`Ask couldn't finish this run — ${detail}`]);
    expect(failed.messages?.[0]?.status).toBe("failed");
  });
});

describe("a sent message shows what it carried", () => {
  const message = {
    id: "m-1",
    conversation_id: "conversation-1",
    run_id: "run-1",
    role: "user" as const,
    content: "Read this",
    context_refs: [{ kind: "party", id: "11111111-aaaa", label: "Harbour Supplies" }],
    attachment_ids: ["media-1", "media-2"],
    model_id: null,
    created_at: "2026-10-18T00:00:00+00:00",
  };

  it("lists each attached file by name and size, and the records it referenced", () => {
    const snapshot = toSnapshot({
      ...base,
      messages: [message],
      attachmentNames: new Map([["media-1", { name: "bill.pdf", sizeBytes: 2048 }]]),
    });
    const parts = snapshot.messages?.flatMap((m) => m.parts ?? []) ?? [];
    expect(parts).toContainEqual({
      type: "attachment",
      id: "m-1-file-0",
      attachment: { id: "media-1", name: "bill.pdf", sizeBytes: 2048 },
    });
    // A file this browser never saw is still shown, under a generic name.
    expect(parts).toContainEqual({
      type: "attachment",
      id: "m-1-file-1",
      attachment: { id: "media-2", name: "Attached file" },
    });
    expect(parts).toContainEqual({
      type: "status",
      id: "m-1-refs",
      level: "info",
      text: "Referenced: Harbour Supplies",
    });
  });

  it("keeps a message that carries only a file", () => {
    const snapshot = toSnapshot({
      ...base,
      messages: [{ ...message, content: "", context_refs: [], attachment_ids: ["media-1"] }],
    });
    expect(snapshot.messages).toHaveLength(1);
  });
});
