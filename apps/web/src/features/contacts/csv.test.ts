import { describe, expect, it } from "vitest";

import { MAX_IMPORT_ROWS, parseCsv, templateCsv, toImportRows } from "./csv";

describe("parseCsv", () => {
  it("reads plain, quoted and multi-line cells", () => {
    const text = 'name,notes\r\n"Smith, Jones & Co","line one\nline two"\r\n"He said ""hi""",x\n';
    expect(parseCsv(text)).toEqual([
      ["name", "notes"],
      ["Smith, Jones & Co", "line one\nline two"],
      ['He said "hi"', "x"],
    ]);
  });

  it("skips blank lines and a BOM, and keeps empty cells", () => {
    expect(parseCsv("﻿a,b,c\n\n,,\n1,,3")).toEqual([
      ["a", "b", "c"],
      ["1", "", "3"],
    ]);
  });

  it("round-trips generated tables exactly", () => {
    // A deterministic generator: awkward cells survive quote-and-parse.
    let seed = 7;
    const next = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff);
    const alphabet = ["a", "B", " ", ",", '"', "\n", "é", "1", "-"];
    for (let table = 0; table < 100; table++) {
      const cols = 1 + (next() % 4);
      const rows = Array.from({ length: 1 + (next() % 5) }, () =>
        Array.from({ length: cols }, () => {
          const length = 1 + (next() % 6);
          let cell = "";
          for (let i = 0; i < length; i++) cell += alphabet[next() % alphabet.length];
          // A cell that is only whitespace would read as a blank line when it is the whole row.
          return cell.trim() === "" ? "x" + cell : cell;
        }),
      );
      const encoded = rows
        .map((r) => r.map((c) => `"${c.replace(/"/g, '""')}"`).join(","))
        .join("\r\n");
      expect(parseCsv(encoded)).toEqual(rows);
    }
  });
});

describe("toImportRows", () => {
  it("maps headers and aliases, uppercases codes and numbers lines like the sheet", () => {
    const parsed = toImportRows(
      parseCsv(
        "Name,GSTIN,State,currency,Tax treatment,Role,Colour\nAcme,27aapfu0939f1zv,Maharashtra,inr,special economic zone,vendor|payee,red\n,,,,,,\n",
      ),
      "CUSTOMER",
    );
    expect(parsed.fatal).toBeNull();
    expect(parsed.ignoredColumns).toEqual(["Colour"]);
    expect(parsed.rows).toHaveLength(1);
    expect(parsed.rows[0]).toMatchObject({
      row: 2,
      name: "Acme",
      roles: ["VENDOR", "PAYEE"],
      tax_number: "27aapfu0939f1zv",
      address_region: "Maharashtra",
      default_currency: "INR",
      tax_treatment: "SPECIAL_ECONOMIC_ZONE",
    });
  });

  it("falls back to the page's role and omits blank cells", () => {
    const [row] = toImportRows(parseCsv("name,email\nAcme,"), "VENDOR").rows;
    expect(row?.roles).toEqual(["VENDOR"]);
    expect(row).not.toHaveProperty("email");
  });

  it("reports a file that cannot be imported", () => {
    expect(toImportRows([], "CUSTOMER").fatal).toMatch(/empty/);
    expect(toImportRows(parseCsv("email\na@b.c"), "CUSTOMER").fatal).toMatch(/"name" column/);
    expect(toImportRows(parseCsv("name"), "CUSTOMER").fatal).toMatch(/no rows/);
    const big = ["name", ...Array.from({ length: MAX_IMPORT_ROWS + 1 }, (_, i) => `P${i}`)].join(
      "\n",
    );
    expect(toImportRows(parseCsv(big), "CUSTOMER").fatal).toMatch(/up to 500/);
  });

  it("keeps money as text and the template parses back to one row", () => {
    const parsed = toImportRows(parseCsv(templateCsv()), "CUSTOMER");
    expect(parsed.fatal).toBeNull();
    expect(parsed.rows).toHaveLength(1);
    expect(parsed.rows[0]?.credit_limit).toBe("250000");
    expect(typeof parsed.rows[0]?.credit_limit).toBe("string");
  });
});
