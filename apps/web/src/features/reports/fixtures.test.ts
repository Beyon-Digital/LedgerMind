//! The server writes report files itself. These fixtures are read by its tests
//! too (`apps/core/tests/fixtures/report_tables`), so a label or a row changed
//! on one side only fails on the other.

import { readFileSync, readdirSync } from "node:fs";
import { resolve } from "node:path";

import { budgetTable, cashFlowTable } from "@finops/api-client";
import { expect, it } from "vitest";

import { tableToCsv } from "./csv";
import {
  agingTable,
  balanceTable,
  incomeTable,
  statementTable,
  tieOutTable,
  trialTable,
  type ReportTable,
} from "./model";

const DIRECTORY = resolve(process.cwd(), "../core/tests/fixtures/report_tables");

interface Fixture {
  report: string;
  party_names: Record<string, string>;
  pages: never[];
  expected: { table: { rows: unknown[] } | null; csv: string | null };
}

function tableOf({ report, pages, party_names }: Fixture): ReportTable | null {
  const [first] = pages as [never];
  switch (report) {
    case "income_statement":
      return incomeTable(first);
    case "balance_sheet":
      return balanceTable(first);
    case "trial_balance":
      return trialTable(first);
    case "ar_aging":
    case "ap_aging":
      return agingTable(pages, new Map(Object.entries(party_names)));
    case "customer_statement":
    case "vendor_statement":
      return statementTable(pages);
    case "control_tie_out":
      return tieOutTable(first);
    case "cash_flow":
      return cashFlowTable(first);
    case "budget_vs_actual":
      return budgetTable(first);
    default:
      throw new Error(`No table for ${report}`);
  }
}

const names = readdirSync(DIRECTORY).filter((name) => name.endsWith(".json"));

it("has every report the server exports", () => {
  expect(names.length).toBeGreaterThanOrEqual(11);
});

it.each(names)("lays %s out as the server's file does", (name) => {
  const fixture = JSON.parse(readFileSync(resolve(DIRECTORY, name), "utf8")) as Fixture;
  const table = tableOf(fixture);
  expect(table?.rows ?? null).toEqual(fixture.expected.table?.rows ?? null);
  expect(table ? tableToCsv(table) : null).toBe(fixture.expected.csv);
});
