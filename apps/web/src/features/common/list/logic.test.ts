import { describe, expect, it, vi } from "vitest";
import { ApiError } from "@finops/api-client";

import { inWords, MAX_BATCH, NOT_TRIED, runBatches, runEach, type BulkOutcome } from "./bulk";
import { moneyOrder, sortRows, type ListColumn } from "./columns";
import { toCsv } from "./csv";

interface Row {
  id: string;
  name: string;
  amount: string | null;
  currency: string;
}
const row = (id: string, amount: string | null, currency = "INR", name = id): Row => ({
  id,
  name,
  amount,
  currency,
});
const COLUMNS: ListColumn<Row>[] = [
  {
    id: "name",
    label: "Name",
    lead: true,
    cell: (r) => r.name,
    sortBy: (r) => r.name,
    csv: [{ label: "Name", value: (r) => r.name }],
  },
  {
    id: "amount",
    label: "Amount",
    cell: (r) => r.amount,
    sortBy: (r) => moneyOrder(r.amount, r.currency),
    csv: [
      { label: "Amount", value: (r) => r.amount },
      { label: "Currency", value: (r) => r.currency },
    ],
  },
  { id: "actions", label: "Actions", controls: true, cell: () => null },
];
const ids = (rows: Row[]) => rows.map((r) => r.id);

describe("sorting", () => {
  it("orders exact money beyond a float's precision, and by size rather than text", () => {
    const rows = [
      row("a", "99999999999999999999.1235"),
      row("b", "99999999999999999999.1234"),
      row("c", "9.0000"),
      row("d", "-10.0000"),
    ];
    const by = (direction: "ascending" | "descending") =>
      ids(sortRows(rows, COLUMNS, { column: "amount", direction }));
    expect(by("ascending")).toEqual(["d", "c", "b", "a"]);
    expect(by("descending")).toEqual(["a", "b", "c", "d"]);
  });

  it("keeps currencies apart and rows with no amount last, either way", () => {
    const rows = [
      row("x", null),
      row("u", "1.0000", "USD"),
      row("i", "900.0000"),
      row("e", "5.0000"),
    ];
    const by = (direction: "ascending" | "descending") =>
      ids(sortRows(rows, COLUMNS, { column: "amount", direction }));
    expect(by("ascending")).toEqual(["e", "i", "u", "x"]);
    expect(by("descending")).toEqual(["u", "i", "e", "x"]);
  });

  it("reads numbers inside names, and leaves the server's order when nothing is chosen", () => {
    const rows = [row("10", null, "INR", "INV-10"), row("9", null, "INR", "inv-9")];
    expect(ids(sortRows(rows, COLUMNS, { column: "name", direction: "ascending" }))).toEqual([
      "9",
      "10",
    ]);
    expect(ids(sortRows(rows, COLUMNS, null))).toEqual(["10", "9"]);
    expect(ids(sortRows(rows, COLUMNS, { column: "gone", direction: "ascending" }))).toEqual([
      "10",
      "9",
    ]);
  });
});

describe("CSV", () => {
  it("writes money exactly as the server sent it, and only the columns given", () => {
    expect(toCsv(COLUMNS, [row("a", "99999999999999999999.1200", "INR", "Orbit")])).toBe(
      "Name,Amount,Currency\r\nOrbit,99999999999999999999.1200,INR\r\n",
    );
    expect(toCsv(COLUMNS.slice(0, 1), [row("a", "1.0000")])).toBe("Name\r\na\r\n");
  });

  it("quotes what needs it and never lets a name run as a formula, but leaves a negative amount", () => {
    const rows = [row("a", "-12.5000", "INR", '=HYPERLINK("x"), Ltd'), row("b", null, "", "-Dash")];
    expect(toCsv(COLUMNS, rows)).toBe(
      `Name,Amount,Currency\r\n"'=HYPERLINK(""x""), Ltd",-12.5000,INR\r\n'-Dash,,\r\n`,
    );
  });
});

describe("why a row was not done", () => {
  it.each([
    ["[CONFLICT] That period is closed. (409)", "That period is closed."],
    ["document_not_draft:ISSUED", "Refused: document not draft."],
    ["capability:bill:approve", "You do not have permission to do this."],
    ["Another person has to approve it.", "Another person has to approve it."],
  ])("says %s as %s", (raw, said) => expect(inWords(new Error(raw))).toBe(said));
});

describe("one command per row", () => {
  const collect = () => {
    const outcomes: BulkOutcome[] = [];
    return { outcomes, onOutcome: (outcome: BulkOutcome) => void outcomes.push(outcome) };
  };
  const rowId = (id: string) => id;

  it("carries on past a refusal and says why in words, marking only the refused row", async () => {
    const { outcomes, onOutcome } = collect();
    const onRefused = vi.fn();
    const order: string[] = [];
    await runEach({
      rows: ["a", "b", "c"],
      rowId,
      stopped: () => false,
      onOutcome,
      onRefused,
      run: async (id) => {
        order.push(id);
        if (id === "b")
          throw new ApiError(409, "conflict", "[CONFLICT] That period is closed. (409)");
      },
    });
    expect(order).toEqual(["a", "b", "c"]);
    expect(outcomes).toEqual([
      { id: "a", error: null },
      { id: "b", error: "That period is closed." },
      { id: "c", error: null },
    ]);
    expect(onRefused.mock.calls).toEqual([["b"]]);
  });

  it("ends when the network goes: the rest are not tried, and no attempt is spent", async () => {
    const { outcomes, onOutcome } = collect();
    const onRefused = vi.fn();
    const run = vi.fn(async (id: string) => {
      if (id === "b") throw new ApiError(0, "network", "Network request failed");
    });
    await runEach({
      rows: ["a", "b", "c", "d"],
      rowId,
      stopped: () => false,
      onOutcome,
      onRefused,
      run,
    });
    expect(run).toHaveBeenCalledTimes(2);
    expect(outcomes.slice(2)).toEqual([
      { id: "c", error: NOT_TRIED },
      { id: "d", error: NOT_TRIED },
    ]);
    expect(onRefused).not.toHaveBeenCalled();
  });

  it("asks before every row whether to stop", async () => {
    const { outcomes, onOutcome } = collect();
    const run = vi.fn(async () => undefined);
    await runEach({
      rows: ["a", "b", "c"],
      rowId,
      stopped: () => run.mock.calls.length >= 1,
      onOutcome,
      run,
    });
    expect(run).toHaveBeenCalledTimes(1);
    expect(outcomes.map((o) => o.error)).toEqual([null, NOT_TRIED, NOT_TRIED]);
  });
});

describe("a command that takes many", () => {
  it("sends at most a hundred at a time and answers for every row", async () => {
    const rows = Array.from({ length: 250 }, (_, i) => `r${i}`);
    const sizes: number[] = [];
    const outcomes: BulkOutcome[] = [];
    await runBatches({
      rows,
      rowId: (id) => id,
      stopped: () => false,
      onOutcome: (outcome) => void outcomes.push(outcome),
      runBatch: async (batch) => {
        sizes.push(batch.length);
        if (sizes.length === 2) throw new ApiError(400, "validation", "Too late (400)");
        // The server forgets one row in the last batch.
        return batch.filter((id) => id !== "r249").map((id) => ({ id, error: null }));
      },
    });
    expect(MAX_BATCH).toBe(100);
    expect(sizes).toEqual([100, 100, 50]);
    expect(outcomes).toHaveLength(250);
    expect(outcomes.filter((o) => o.error === null)).toHaveLength(149);
    expect(outcomes.filter((o) => o.error === "Too late")).toHaveLength(100);
    expect(outcomes.at(-1)).toEqual({ id: "r249", error: "No answer for this one. Check it." });
  });
});
