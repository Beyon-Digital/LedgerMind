import type { TriggerRun } from "@finops/api-client";
import { triggerTaskRow } from "../src/screens/tasks/trigger-rows";

const NOW = Date.parse("2026-11-18T12:00:00Z");

const run = (over: Partial<TriggerRun>): TriggerRun => ({
  run_id: "r1",
  conversation_id: "c1",
  kind: "DOCUMENT_REGISTERED",
  status: "completed",
  created_at: "2026-11-18T10:00:00Z",
  updated_at: "2026-11-18T11:00:00Z",
  error_code: null,
  proposal: null,
  ...over,
});
const proposal = (over: Partial<NonNullable<TriggerRun["proposal"]>> = {}) => ({
  id: "p1",
  status: "pending",
  headline: "Draft a bill for Acme",
  expires_at: "2026-11-18T17:00:00Z",
  ...over,
});

describe("automatic runs as Tasks rows", () => {
  it("shows a draft to review with the time left, and opens its approval", () => {
    expect(
      triggerTaskRow(
        run({ status: "awaiting_approval", proposal: proposal() }),
        NOW,
      ),
    ).toEqual({
      key: "trigger:r1",
      title: "Review what the AI drafted",
      subtitle:
        "Draft a bill for Acme · Expires in 5 hours · Started automatically: supplier bill uploaded",
      status: { label: "To review", tone: "warning" },
      icon: "tasks",
      route: "/ask/proposal?run=r1",
    });
  });

  it("says a draft past its time has expired, and a one-unit span in the singular", () => {
    expect(
      triggerTaskRow(
        run({
          status: "awaiting_approval",
          proposal: proposal({ expires_at: "2026-11-18T11:00:00Z" }),
        }),
        NOW,
      )?.subtitle,
    ).toContain("Expired 1 hour ago");
    expect(
      triggerTaskRow(
        run({
          status: "awaiting_approval",
          proposal: proposal({ expires_at: null }),
        }),
        NOW,
      )?.subtitle,
    ).toContain("Started 2 hours ago");
  });

  it("shows a failure in plain words with a text label, never the code", () => {
    const row = triggerTaskRow(
      run({
        status: "failed",
        kind: "BANK_IMPORT_COMMITTED",
        error_code: "provider_timeout",
        conversation_id: "a b",
      }),
      NOW,
    );
    expect(row).toMatchObject({
      title: "An automatic AI task failed",
      subtitle:
        "The AI service took too long to answer. · Failed 1 hour ago · Started automatically: bank import",
      status: { label: "Failed", tone: "danger" },
      route: "/ask?conversation=a%20b",
    });
    expect(JSON.stringify(row)).not.toContain("provider_timeout");
  });

  it("shows a draft that expired unreviewed, and nothing else that completed", () => {
    expect(
      triggerTaskRow(
        run({
          status: "completed",
          kind: "DAILY_SWEEP",
          proposal: proposal({
            status: "expired",
            expires_at: "2026-11-16T12:00:00Z",
          }),
        }),
        NOW,
      ),
    ).toMatchObject({
      title: "An AI draft expired unreviewed",
      subtitle:
        "Draft a bill for Acme · Expired 2 days ago · Started automatically: daily review",
      status: { label: "Expired", tone: "neutral" },
      route: "/ask?conversation=c1",
    });
    expect(triggerTaskRow(run({ status: "completed" }), NOW)).toBeNull();
    expect(
      triggerTaskRow(
        run({
          status: "completed",
          proposal: proposal({ status: "approved" }),
        }),
        NOW,
      ),
    ).toBeNull();
    expect(triggerTaskRow(run({ status: "running" }), NOW)).toBeNull();
  });
});
