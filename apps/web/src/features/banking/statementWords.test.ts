import { describe, expect, it } from "vitest";

import { balanceNotes, fileRefusal, rowProblem } from "./statementWords";

describe("a refused file", () => {
  it.each([
    ["[FORBIDDEN] mt940_no_statement (403)", "This is not an MT940 file. Check the import format."],
    [
      "mt940_closing_balance_missing:statement1",
      "The closing balance is missing, so the file is incomplete. Download it again.",
    ],
    [
      "mt940_opening_balance_invalid:statement3",
      "Statement 3: The opening balance could not be read. Download the file again.",
    ],
    ["camt053_not_a_statement", "This CAMT file is not a statement. Ask your bank for CAMT.053."],
    [
      "camt053_unsupported_version:camt.052.001.08",
      "This kind of CAMT file can’t be read. Ask your bank for CAMT.053, version 2 or later.",
    ],
    ["That statement was already staged.", "That statement was already staged."],
  ])("%s", (reason, words) => {
    expect(fileRefusal(reason)).toBe(words);
  });
});

describe("a skipped row", () => {
  it.each([
    ["status:not_booked:PDNG", "not booked by the bank yet"],
    ["value_date:mt940_date", "the date could not be read"],
    ["amount:missing,booking_date:missing", "no amount, no date"],
    ["booking_date:camt_date,value_date:camt_date", "the date could not be read"],
    ["something_new:x", "could not be read"],
    ["date does not match the chosen format", "date does not match the chosen format"],
  ])("%s", (reason, words) => {
    expect(rowProblem(reason)).toBe(words);
  });
});

describe("the bank's own balances", () => {
  it("says nothing when they add up", () => {
    expect(
      balanceNotes(["message:camt.053.001.02", "balance_reconciled:statement1"], "EUR"),
    ).toEqual([]);
  });

  it("names the statement when there are several, and keeps amounts exact", () => {
    const notes = balanceNotes(
      [
        "balance_reconciled:statement1",
        "balance_mismatch:statement2:expected:12345678901234567890.12:computed:-5",
        "balance_unchecked:statement3:malformed_rows",
      ],
      "EUR",
    );
    expect(notes.map((note) => note.tone)).toEqual(["warning", "neutral"]);
    expect(notes[0]!.text).toContain("Statement 2: ");
    expect(notes[0]!.text).toContain("12,345,678,901,234,567,890.12");
    expect(notes[1]!.text).toBe(
      "Statement 3: The closing balance was not checked: some rows could not be read.",
    );
  });
});
