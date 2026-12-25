import { describe, expect, it } from "vitest";

import { csvCell, tableToCsv, toCsv } from "./csv";
import type { ReportTable } from "./model";

describe("csvCell", () => {
  it("quotes every field and doubles embedded quotes", () => {
    expect(csvCell("Acme")).toBe('"Acme"');
    expect(csvCell('Say "hi", then leave')).toBe('"Say ""hi"", then leave"');
    expect(csvCell("line one\nline two")).toBe('"line one\nline two"');
    expect(csvCell("")).toBe('""');
  });

  it("defuses text a spreadsheet would run as a formula", () => {
    expect(csvCell("=SUM(A1:A9)")).toBe(`"'=SUM(A1:A9)"`);
    expect(csvCell("+1 555")).toBe(`"'+1 555"`);
    expect(csvCell("-2+3")).toBe(`"'-2+3"`);
    expect(csvCell("@cmd")).toBe(`"'@cmd"`);
    expect(csvCell("\t=1")).toBe(`"'\t=1"`);
    expect(csvCell('=HYPERLINK("http://x","y")')).toBe(`"'=HYPERLINK(""http://x"",""y"")"`);
  });

  it("leaves plain amounts exactly as the server sent them", () => {
    expect(csvCell("-1234.5000")).toBe('"-1234.5000"');
    expect(csvCell("0.0000")).toBe('"0.0000"');
    expect(csvCell("12345678901234567890.1234")).toBe('"12345678901234567890.1234"');
  });
});

describe("toCsv", () => {
  it("writes a header row then the rows with CRLF line ends", () => {
    expect(
      toCsv(
        ["Name", "Amount"],
        [
          ["Acme", "10.0000"],
          ["=x", "-1.5000"],
        ],
      ),
    ).toBe('"Name","Amount"\r\n"Acme","10.0000"\r\n"\'=x","-1.5000"\r\n');
  });

  it("exports a report table cell for cell, including empty cells", () => {
    const table: ReportTable = {
      columns: [{ label: "Account" }, { label: "Amount", align: "right" }],
      rows: [
        { kind: "section", cells: ["Revenue", ""] },
        { kind: "line", cells: ["4000", "1200.0500"] },
        { kind: "total", cells: ["Total revenue", "1200.0500"] },
      ],
    };
    expect(tableToCsv(table)).toBe(
      '"Account","Amount"\r\n"Revenue",""\r\n"4000","1200.0500"\r\n"Total revenue","1200.0500"\r\n',
    );
  });
});
