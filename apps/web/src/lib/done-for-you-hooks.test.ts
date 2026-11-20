import { describe, expect, it } from "vitest";
import { ApiError } from "@finops/api-client";

import { undoRefusal } from "../features/home/doneForYouWords";
import { CommandRefused, refusalReason } from "./done-for-you-hooks";

/** The message the client builds for the server's `{error:{code,reason}}`. */
const overHttp = (code: string, reason: string, status = 403) =>
  new ApiError(status, "forbidden", `[${code}] ${reason} (${status})`, code);

describe("refusalReason", () => {
  it("is the bare reason for a receipt refusal and for an HTTP error", () => {
    expect(refusalReason(new CommandRefused("journal_carries_tax"))).toBe("journal_carries_tax");
    expect(refusalReason(overHttp("FORBIDDEN", "journal_carries_tax"))).toBe("journal_carries_tax");
    expect(refusalReason(overHttp("FORBIDDEN", "capability:journal.reverse"))).toBe(
      "capability:journal.reverse",
    );
    expect(refusalReason(new Error("boom"))).toBe("boom");
    expect(refusalReason("nope")).toBe("");
  });

  it("leaves a message with no code or status as it is", () => {
    expect(refusalReason(new ApiError(500, "server", "Could not load live data (500)."))).toBe(
      "Could not load live data (500).",
    );
  });

  it("lets a period refusal over HTTP be retried with another date, naming the period", () => {
    const error = overHttp("FORBIDDEN", "period:p-3:state=CLOSED:name=Jan 2026");
    expect(undoRefusal(refusalReason(error))).toEqual({
      words: "The period Jan 2026 is not open. Choose a date in an open period.",
      retry: true,
    });
  });
});
