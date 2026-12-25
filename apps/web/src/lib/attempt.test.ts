import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

import fc from "fast-check";
import { describe, expect, it } from "vitest";
import { ApiError } from "@finops/api-client";

import { newAttempt, Refused } from "./attempt";

type Answer = "done" | "refused" | "lost" | "unknown";
const ERRORS: Record<Exclude<Answer, "done">, () => Error> = {
  refused: () => new ApiError(403, "forbidden", "period_closed", "FORBIDDEN"),
  lost: () => new ApiError(502, "server", "gateway"),
  unknown: () => new ApiError(422, "validation", "outcome", "OUTCOME_UNKNOWN"),
};

/** Sends once and says which key it went under. */
async function send(attempt: ReturnType<typeof newAttempt>, payload: unknown, answer: Answer) {
  let used = "";
  await attempt
    .hold(payload, async (key) => {
      used = key;
      if (answer !== "done") throw ERRORS[answer]();
    })
    .catch(() => undefined);
  return used;
}

describe("an attempt", () => {
  it("gives two openings of a form different keys for the same details", async () => {
    const entry = { description: "Rent", amount: "10.0000" };
    expect(await send(newAttempt("journal.post"), entry, "done")).not.toBe(
      await send(newAttempt("journal.post"), entry, "done"),
    );
  });

  it("keeps its key exactly while the server has not answered, and not after", async () => {
    await fc.assert(
      fc.asyncProperty(
        fc.array(fc.constantFrom<Answer>("done", "refused", "lost", "unknown"), {
          minLength: 2,
          maxLength: 12,
        }),
        async (answers) => {
          const attempt = newAttempt("journal.post");
          const keys: string[] = [];
          for (const answer of answers) keys.push(await send(attempt, { a: 1 }, answer));
          answers.slice(0, -1).forEach((answer, index) => {
            const answered = answer === "done" || answer === "refused";
            expect(keys[index + 1] === keys[index]).toBe(!answered);
          });
        },
      ),
      { numRuns: 100 },
    );
  });

  it("goes back to the same key when an edit is undone before any answer", async () => {
    const attempt = newAttempt("journal.post");
    const first = await send(attempt, { amount: "1" }, "lost");
    expect(await send(attempt, { amount: "2" }, "lost")).not.toBe(first);
    expect(await send(attempt, { amount: "1" }, "lost")).toBe(first);
  });

  it("takes a refusal in words for an answer, and a refused receipt for a failure", async () => {
    const attempt = newAttempt("x");
    const keys: string[] = [];
    for (let i = 0; i < 2; i += 1) {
      await attempt
        .hold(1, async (key) => {
          keys.push(key);
          throw new Refused("No.");
        })
        .catch(() => undefined);
    }
    expect(keys[0]).not.toBe(keys[1]);
    await expect(
      attempt.run(
        1,
        async () => ({ receipt: { state: "DENIED", error_reason: "period_closed" } }) as never,
      ),
    ).rejects.toThrow("period_closed");
  });

  it("keeps the longest operation's key within the server's 128 characters", async () => {
    const key = await send(newAttempt("commercial.document.cancel_replace.lines"), {}, "done");
    expect(key.length).toBeLessThanOrEqual(128);
  });
});

/** Files that may make a key from content, and why that is right there. Any
 * other form uses `Attempt`: a second, identical entry must be recorded. */
const FROM_CONTENT: Record<string, string> = {
  "lib/attempt.ts": "adds the form's mark",
  "app/AuthScreens.tsx": "setting a company up again must find the same company",
  "lib/close.ts": "a readiness check carries the time it was asked",
  "lib/copilot-memory.ts": "names the note it forgets",
  "lib/inbound-email.ts": "carries an attempt",
  "lib/inbox-hooks.ts": "carries an attempt",
  "lib/triggers.ts": "carries the automation's version or a fresh name",
  "features/ask/addDocument.ts": "names the uploaded file",
  "features/banking/bankingImport.ts": "names the statement file or the import",
  "features/banking/send.ts": "carries an attempt",
  "features/expenses/ClaimsListPage.tsx": "carries an attempt",
  "features/expenses/PaidExpensePage.tsx": "carries the form's mark",
  "features/lists/documentActions.ts": "carries an attempt",
  "features/money-out/DocumentReviewPage.tsx": "names the document and its extraction",
  "features/money-out/UploadPage.tsx": "names the uploaded file",
  "features/money-out/api.ts": "carries a random mark",
  "features/money-out/billApprove.ts": "names the bill and carries an attempt",
  "features/tax/GstReturnPanel.tsx": "carries the draft's version",
  "features/tax/TaxRegistrations.tsx": "carries an attempt",
};

describe("no form keys an entry by its content alone", () => {
  it("finds content keys only where they are explained", () => {
    const root = join(__dirname, "..");
    const files = readdirSync(root, { recursive: true, encoding: "utf8" })
      .filter((file) => /\.tsx?$/.test(file) && !/\.test\.|standIn|testServer/.test(file))
      .filter((file) => /commandIdempotencyKey\(/.test(readFileSync(join(root, file), "utf8")))
      .map((file) => relative(root, join(root, file)).split("\\").join("/"));
    expect(files.sort()).toEqual(Object.keys(FROM_CONTENT).sort());
  });
});
