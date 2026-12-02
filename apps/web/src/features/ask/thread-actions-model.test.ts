import { describe, expect, it } from "vitest";
import { toThread } from "./thread-model";

const base: Parameters<typeof toThread>[0] = {
  messages: [],
  liveRunId: null,
  runStatus: undefined,
  runError: null,
  streamEvents: [],
  streamTerminal: false,
  running: false,
};

const message = (over: Record<string, unknown> = {}) => ({
  id: "m-1",
  conversation_id: "conversation-1",
  run_id: "run-1",
  role: "user" as const,
  content: "Who owes me money?" as unknown,
  context_refs: [] as unknown,
  attachment_ids: [] as unknown,
  model_id: null,
  created_at: "2026-10-18T00:00:00+00:00",
  ...over,
});

describe("what an answer knows about itself", () => {
  it("carries the stored message id and its run's id, so a rating and a retry have something to act on", () => {
    const entries = toThread({
      ...base,
      messages: [
        message(),
        message({ id: "m-2", role: "assistant", content: "Two invoices." }),
        message({ id: "m-3", run_id: "run-2" }),
        message({ id: "m-4", run_id: "run-2", role: "assistant", content: "Three bills." }),
      ],
    });
    const answers = entries.filter((entry) => entry.kind === "assistant");
    expect(answers).toMatchObject([
      { id: "m-2", messageId: "m-2", runId: "run-1" },
      { id: "m-4", messageId: "m-4", runId: "run-2" },
    ]);
  });

  it("gives a live answer its run but no message yet", () => {
    const entries = toThread({
      ...base,
      liveRunId: "run-3",
      runStatus: "completed",
      streamEvents: [{ sequence: 1, event_type: "message.delta", data: { delta: "Done." } }],
      streamTerminal: true,
    });
    const live = entries[entries.length - 1];
    expect(live).toMatchObject({ kind: "assistant", runId: "run-3", state: "complete" });
    expect(live).not.toHaveProperty("messageId");
  });

  it("reads each run's credits from the run's own row, and leaves none where the server named none", () => {
    const entries = toThread({
      ...base,
      messages: [
        message({ id: "m-2", role: "assistant", content: "Two invoices." }),
        message({ id: "m-4", run_id: "run-2", role: "assistant", content: "Three bills." }),
      ],
      runCredits: new Map([
        ["run-1", "1.250000"],
        ["run-2", null],
      ]),
    });
    expect(entries[0]).toMatchObject({ credits: "1.250000" });
    expect(entries[1]).not.toHaveProperty("credits");
  });
});
