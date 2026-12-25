import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import {
  BANK_LINE_SORTS,
  CLAIM_SORTS,
  DOCUMENT_SORTS,
  sortParams,
} from "./list-sort";

describe("server-side sorting", () => {
  it("sends an order the server takes, and nothing for one it does not", () => {
    expect(
      sortParams(DOCUMENT_SORTS, { column: "due", direction: "descending" }),
    ).toEqual({ sort: "due", direction: "desc" });
    expect(
      sortParams(CLAIM_SORTS, { column: "date", direction: "ascending" }),
    ).toEqual({ sort: "date", direction: "asc" });
    expect(
      sortParams(BANK_LINE_SORTS, {
        column: "suggestion",
        direction: "ascending",
      }),
    ).toEqual({});
    expect(sortParams(DOCUMENT_SORTS, null)).toEqual({});
  });

  it("lists exactly the columns the server allows", () => {
    const source = readFileSync(
      fileURLToPath(
        new URL(
          "../../../apps/core/src/api/v2/suite/sorting.rs",
          import.meta.url,
        ),
      ),
      "utf8",
    );
    const allowed = (list: string) => {
      const block = source.split(`pub static ${list}: `)[1]!.split("\n];")[0]!;
      return [...block.matchAll(/name: "(\w+)"/g)].map((m) => m[1]);
    };
    expect(allowed("DOCUMENTS")).toEqual([...DOCUMENT_SORTS]);
    expect(allowed("CLAIMS")).toEqual([...CLAIM_SORTS]);
    expect(allowed("BANK_LINES")).toEqual([...BANK_LINE_SORTS]);
  });
});
