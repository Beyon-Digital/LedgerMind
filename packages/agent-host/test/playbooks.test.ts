import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { mapExport } from "../src/imports/playbooks.ts";

const fixture = (name: string) => readFile(new URL(`./fixtures/${name}`, import.meta.url), "utf8");

test("Tally XML ledgers under debtors and creditors become contacts", async () => {
  const { rows, ignored } = mapExport("tally", await fixture("tally-masters.xml"), "CUSTOMER");
  assert.deepEqual(
    rows.map((r) => [r.name, r.roles[0]]),
    [
      ["Acme & Sons", "CUSTOMER"],
      ["Bright Papers", "VENDOR"],
    ],
  );
  assert.equal(rows[0]!.tax_number, "27AAPFU0939F1ZV");
  assert.equal(rows[0]!.tax_type, "GSTIN");
  assert.equal(rows[0]!.address_line1, "1 Market Road, Camp");
  assert.equal(rows[0]!.address_country, "IN");
  assert.match(ignored[0]!, /1 ledgers outside/);
});

test("QuickBooks reports are read past their title block and totals", async () => {
  const { rows } = mapExport("quickbooks", await fixture("quickbooks-customers.csv"), "CUSTOMER");
  assert.deepEqual(
    rows.map((r) => r.name),
    ["Cedar Studio", "Dune Labs"],
  );
  assert.equal(rows[0]!.phone, "(415) 555-0100");
  assert.equal(rows[0]!.email, "ap@cedar.example");
});

test("Xero keeps an unknown country as a note instead of filing it as India", async () => {
  const { rows } = mapExport("xero", await fixture("xero-contacts.csv"), "VENDOR");
  assert.equal(rows[0]!.address_country, "GB");
  assert.equal(rows[0]!.tax_type, "VAT");
  assert.equal(rows[1]!.address_line1, undefined);
  assert.match(rows[1]!.notes!, /Atlantis/);
});

test("Zoho columns map, quoted commas survive and money is never read", async () => {
  const { rows, ignored, skipped } = mapExport(
    "zoho",
    await fixture("zoho-contacts.csv"),
    "CUSTOMER",
  );
  assert.equal(rows[0]!.name, "Erode Textiles, Unit 2");
  assert.equal(rows[0]!.default_currency, "INR");
  assert.ok(ignored.includes("Opening Balance"));
  assert.equal(skipped.length, 1);
  assert.ok(!JSON.stringify(rows).includes("125000"));
});

test("a file that is not an export is refused", () => {
  assert.throws(() => mapExport("xero", "a,b\n1,2", "CUSTOMER"), /no name column/);
  assert.throws(() => mapExport("tally", "<ENVELOPE></ENVELOPE>", "CUSTOMER"), /No ledgers/);
  assert.throws(
    () => mapExport("zoho", `Display Name,Phone\n${"x,1\n".repeat(501)}`, "CUSTOMER"),
    /up to 500/,
  );
});
