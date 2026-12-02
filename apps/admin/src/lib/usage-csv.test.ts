import { describe, expect, it } from "vitest";

import type { AiUsageRow } from "./types";
import { buildUsageCsv, csvText } from "./usage-csv";

const row = (patch: Partial<AiUsageRow> = {}): AiUsageRow => ({
  day: "2026-12-01",
  model_id: "gpt-4o",
  runs: 12,
  prompt_tokens: 12000,
  completion_tokens: 4800,
  credits: "57.600000",
  ...patch,
});

describe("buildUsageCsv", () => {
  it("writes a header and one line per row, credits exactly as received", () => {
    expect(buildUsageCsv([row(), row({ day: "2026-12-02", credits: "0.000001" })])).toBe(
      [
        "day,model_id,runs,prompt_tokens,completion_tokens,credits",
        "2026-12-01,gpt-4o,12,12000,4800,57.600000",
        "2026-12-02,gpt-4o,12,12000,4800,0.000001",
        "",
      ].join("\r\n"),
    );
  });

  it("is just the header for no rows", () => {
    expect(buildUsageCsv([])).toBe("day,model_id,runs,prompt_tokens,completion_tokens,credits\r\n");
  });

  it("quotes cells that hold commas, quotes or line breaks", () => {
    const csv = buildUsageCsv([row({ model_id: 'we"ird,model\nid' })]);
    expect(csv).toContain('"we""ird,model\nid"');
  });

  it("keeps a spreadsheet from running a model id that starts like a formula", () => {
    expect(csvText("=SUM(A1)")).toBe("'=SUM(A1)");
    expect(csvText("@cmd")).toBe("'@cmd");
    expect(csvText("-1+1")).toBe("'-1+1");
    expect(csvText("gpt-4o")).toBe("gpt-4o");
  });
});
