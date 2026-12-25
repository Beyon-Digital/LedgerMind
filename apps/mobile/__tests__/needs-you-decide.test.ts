import {
  copilotApi,
  financeV2Api,
  type ExecutionResult,
} from "@finops/api-client";

import { decideNeed } from "../src/lib/needs-you-decide";
import { needItem } from "../test-support/surface-fixtures";

afterEach(() => jest.restoreAllMocks());

const ok = { receipt: { state: "SUCCEEDED", result: {} } } as ExecutionResult;

describe("deciding a Needs-you row", () => {
  it("runs the path the server named, and repeats a decision's key only until it is answered", async () => {
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockRejectedValueOnce(new Error("lost"))
      .mockResolvedValue(ok);
    await expect(decideNeed(needItem(), "APPROVE")).rejects.toThrow("lost");
    await decideNeed(needItem(), "APPROVE");
    expect(command.mock.calls[1]?.[2]).toBe(command.mock.calls[0]?.[2]);
    // Answered: what was refused then can be decided afresh.
    await decideNeed(needItem(), "APPROVE");
    expect(command.mock.calls[2]?.[2]).not.toBe(command.mock.calls[0]?.[2]);
  });

  it("offers a held AI approval only its reject: approving it is never sent", async () => {
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(ok);
    const held = needItem({
      decide: {
        kind: "reject_only",
        why: "Reject it, or ask Copilot to do it.",
        reject: { via: "workflow.approval.decide", id: "a1" },
        ask_copilot: { kind: "ai_action", id: "a1" },
      },
    });
    await expect(decideNeed(held, "APPROVE")).rejects.toThrow(/own page/);
    expect(command).not.toHaveBeenCalled();
    await decideNeed(held, "REJECT");
    expect(command).toHaveBeenCalledTimes(1);
  });

  it("does not guess at a deciding path it does not know, nor decide a row that has none", async () => {
    const command = jest.spyOn(financeV2Api, "commandWithRecovery");
    const unknown = needItem({
      decide: {
        kind: "inline",
        approve: { via: "something.new", id: "x" },
        reject: { via: "something.new", id: "x" },
      },
    });
    await expect(decideNeed(unknown, "APPROVE")).rejects.toThrow(/own page/);
    for (const decide of [
      { kind: "open_record", href_kind: "bill", id: "b1" },
      { kind: "none", why: "Nothing to do here" },
    ] as const) {
      await expect(decideNeed(needItem({ decide }), "REJECT")).rejects.toThrow(
        /own page/,
      );
    }
    expect(command).not.toHaveBeenCalled();
  });

  it("reads the receipt's own verdict, not the HTTP status", async () => {
    jest.spyOn(financeV2Api, "commandWithRecovery").mockResolvedValue({
      receipt: { state: "DENIED", error_reason: "Period is closed" },
    } as ExecutionResult);
    await expect(decideNeed(needItem(), "APPROVE")).rejects.toThrow(
      "Period is closed",
    );
  });

  it("decides a suggestion and a proposal through their own routes", async () => {
    const accept = jest
      .spyOn(copilotApi, "acceptSuggestion")
      .mockResolvedValue(undefined);
    const reject = jest
      .spyOn(copilotApi, "rejectProposal")
      .mockResolvedValue({ run_id: "r" });
    await decideNeed(
      needItem({
        decide: {
          kind: "inline",
          approve: { via: "copilot.suggestion.accept", id: "s1" },
          reject: { via: "agent.suggestion.reject", id: "s1" },
        },
      }),
      "APPROVE",
    );
    expect(accept).toHaveBeenCalledWith("s1", {});
    await decideNeed(
      needItem({
        decide: {
          kind: "inline",
          approve: { via: "copilot.proposal.approve", id: "p1" },
          reject: { via: "copilot.proposal.reject", id: "p1" },
        },
      }),
      "REJECT",
    );
    expect(reject).toHaveBeenCalledWith("p1", {});
  });
});
