import { createHash } from "node:crypto";

import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import type { BankAccount } from "../suite/api";
import { MAX_FILE_BYTES } from "./bankingImport";
import { ImportDialog } from "./ImportDialog";

const TENANT = "import-dialog-tenant";
const json = (data: unknown) =>
  new Response(JSON.stringify(data), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
const ok = (result: Record<string, unknown>) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });

const ACCOUNT: BankAccount = {
  bank_account_id: "bank-1",
  account_key: "operating",
  display_name: "Operating account",
  institution: "First Bank",
  currency: "INR",
  external_ref_masked: "****1234",
  connector: "CSV",
  posting_role: "LEDGER",
  ledger_account_id: "ledger-1",
  status: "ACTIVE",
  row_version: 1,
};

const staged = (over: Record<string, unknown>) => ({
  row_index: 0,
  status: "PARSED",
  booking_date: "2026-03-01",
  amount: "10.0000",
  currency: "INR",
  direction: "DEBIT",
  description: null,
  reference: null,
  payee: null,
  parse_error: null,
  ...over,
});

let client: QueryClient;
let commands: { operation: string; payload: Record<string, unknown> }[];
let uploads: number;
let uploadSizes: number[];
let stages: number;
let responses: Record<string, () => Response>;
let stagedRows: unknown[];
let assumptions: string[];
let postedByRules: number;

beforeEach(() => {
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  commands = [];
  uploads = 0;
  uploadSizes = [];
  stages = 0;
  stagedRows = [];
  assumptions = [];
  postedByRules = 0;
  responses = {};
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input, init = {}) => {
      const path = new URL(String(input)).pathname;
      if (path.endsWith("/context/active_primary_book")) return json({ ok: true, data: "book-1" });
      if (path === "/api/v1/media") {
        uploads += 1;
        uploadSizes.push((init.body as Blob).size);
        return json({
          object: {
            id: "11111111-1111-1111-1111-111111111111",
            bucket: "media",
            object_key: "statement.csv",
            checksum_sha256: "a".repeat(64),
            size_bytes: 9000,
            original_filename: "big.csv",
          },
        });
      }
      if (path.endsWith("/reads/banking/get_import"))
        return json({
          ok: true,
          data: { import_id: "import-1", assumptions, posted_by_rules: postedByRules },
        });
      if (path.endsWith("/reads/banking/list_staged_rows"))
        return json({ ok: true, data: { items: stagedRows, next_cursor: null } });
      const command = /\/commands\/([^/]+)$/.exec(path)?.[1];
      if (command) {
        const body = JSON.parse(String(init.body)) as { payload: Record<string, unknown> };
        commands.push({ operation: command, payload: body.payload });
        const custom = responses[command];
        if (custom) return custom();
        if (command === "evidence.register") return ok({ evidence_id: "evidence-1" });
        if (command === "banking.import.stage") {
          stages += 1;
          return ok({ import_id: `import-${stages}` });
        }
        if (command === "banking.import.parse") return ok({ parsed: 2, malformed: 1 });
        if (command === "banking.import.commit")
          return ok({ committed: 2, deduplicated: 0, malformed: 1 });
      }
      return json({});
    }),
  });
});

afterEach(() => {
  cleanup();
  client.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function renderDialog() {
  return render(
    <QueryClientProvider client={client}>
      <ImportDialog open onOpenChange={() => undefined} accounts={[ACCOUNT]} />
    </QueryClientProvider>,
  );
}

async function chooseFile(file: File) {
  const dialog = await screen.findByRole("dialog", { name: "Import a statement" });
  const input = document.querySelector<HTMLInputElement>('input[type="file"]')!;
  fireEvent.change(input, { target: { files: [file] } });
  return dialog;
}

const command = (name: string) => commands.find((c) => c.operation === name);
const bytesOf = (text: string) => Array.from(new TextEncoder().encode(text));

describe("ImportDialog: CSV setup", () => {
  it("offers the file's headers and sends a signed-amount mapping with the bytes inline", async () => {
    const user = userEvent.setup();
    renderDialog();
    const text = "Date,Memo,Amount\n2026-03-01,Coffee,-4.50\n";
    const dialog = await chooseFile(new File([text], "march.csv", { type: "text/csv" }));

    const date = await within(dialog).findByRole("combobox", { name: /Which column is the date/ });
    await waitFor(() => expect(date).toHaveTextContent("Date"));
    expect(
      within(dialog).getByRole("combobox", { name: /Which column is the amount/ }),
    ).toHaveTextContent("Amount");
    expect(
      within(dialog).getByRole("combobox", { name: /Which column is the description/ }),
    ).toHaveTextContent("Memo");

    await user.click(within(dialog).getByRole("button", { name: "Check file" }));

    await waitFor(() => expect(command("banking.import.parse")).toBeDefined());
    expect(command("banking.import.stage")?.payload).toEqual({
      bank_account_id: "bank-1",
      source_kind: "CSV",
      source_name: "march.csv",
      parser_name: "csv",
      parser_version: 1,
      content: bytesOf(text),
      mapping: {
        encoding: "utf-8",
        delimiter: ",",
        has_header: true,
        date_format: "%Y-%m-%d",
        decimal_separator: ".",
        amount_mode: "SIGNED",
        sign_rule: { negative_is_debit: true },
        columns: { booking_date: "Date", amount: "Amount", description: "Memo" },
        currency_default: "INR",
      },
      review: true,
    });
    // Checked, not imported: that waits for the person.
    expect(command("banking.import.commit")).toBeUndefined();
    expect(command("evidence.register")).toBeUndefined();
    expect(uploads).toBe(0);
    expect(command("banking.import.parse")?.payload).toEqual({ import_id: "import-1" });
  });

  it("detects a semicolon file with separate debit and credit columns", async () => {
    const user = userEvent.setup();
    renderDialog();
    const dialog = await chooseFile(
      new File(["Booking date;Narrative;Debit;Credit\n"], "bank.csv", { type: "text/csv" }),
    );
    await waitFor(() =>
      expect(
        within(dialog).getByRole("combobox", { name: /Which column is the debit/ }),
      ).toHaveTextContent("Debit"),
    );
    expect(within(dialog).getByRole("combobox", { name: "Delimiter" })).toHaveTextContent(
      "Semicolon",
    );

    // The person picks the day-first date layout.
    await user.click(within(dialog).getByRole("combobox", { name: "Date format" }));
    await user.click(await screen.findByRole("option", { name: /day\/month\/year/ }));
    await user.click(within(dialog).getByRole("button", { name: "Check file" }));

    await waitFor(() => expect(command("banking.import.stage")).toBeDefined());
    const mapping = command("banking.import.stage")!.payload.mapping as Record<string, unknown>;
    expect(mapping).toMatchObject({
      delimiter: ";",
      date_format: "%d/%m/%Y",
      amount_mode: "SPLIT",
      columns: { booking_date: "Booking date", debit: "Debit", credit: "Credit" },
    });
    expect(mapping).not.toHaveProperty("sign_rule");
  });

  it("will not check a CSV until the required columns are chosen", async () => {
    renderDialog();
    const dialog = await chooseFile(new File(["Foo,Bar\n"], "odd.csv", { type: "text/csv" }));
    await within(dialog).findByRole("combobox", { name: /Which column is the date/ });
    expect(within(dialog).getByRole("button", { name: "Check file" })).toBeDisabled();
    expect(within(dialog).getByText("Choose the date column.")).toBeInTheDocument();
  });
});

describe("ImportDialog: size paths", () => {
  it("stages a file over 8 KiB by evidence, not inline", async () => {
    const user = userEvent.setup();
    renderDialog();
    const rows = "2026-03-01,Coffee shop purchase,-4.50\n".repeat(300);
    const text = `Date,Memo,Amount\n${rows}`;
    expect(new TextEncoder().encode(text).length).toBeGreaterThan(8192);
    const dialog = await chooseFile(new File([text], "big.csv", { type: "text/csv" }));
    await waitFor(() =>
      expect(
        within(dialog).getByRole("combobox", { name: /Which column is the amount/ }),
      ).toHaveTextContent("Amount"),
    );

    await user.click(within(dialog).getByRole("button", { name: "Check file" }));

    await waitFor(() => expect(command("banking.import.parse")).toBeDefined());
    expect(uploads).toBe(1);
    expect(command("evidence.register")?.payload).toMatchObject({
      document_type: "BANK_STATEMENT",
      source_object_key: "statement.csv",
      book_id: "book-1",
    });
    const stage = command("banking.import.stage")!.payload;
    expect(stage.evidence_id).toBe("evidence-1");
    expect(stage).not.toHaveProperty("content");
    expect(stage).toMatchObject({ source_kind: "CSV", parser_name: "csv", parser_version: 1 });
  });

  it("refuses a file over 4 MB before sending anything", async () => {
    renderDialog();
    const big = new File([new Uint8Array(MAX_FILE_BYTES + 1)], "huge.csv", { type: "text/csv" });
    const dialog = await chooseFile(big);

    expect(await within(dialog).findByText(/over 4 MB/)).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Check file" })).toBeDisabled();
    expect(commands).toHaveLength(0);
    expect(uploads).toBe(0);
  });

  it("stages an OFX file with the declared parser version and an empty mapping", async () => {
    const user = userEvent.setup();
    renderDialog();
    const text = "OFXHEADER:100\nDATA:OFXSGML\n<OFX></OFX>";
    const dialog = await chooseFile(new File([text], "export.ofx"));
    await within(dialog).findByRole("combobox", { name: "OFX version" });

    await user.click(within(dialog).getByRole("button", { name: "Check file" }));

    await waitFor(() => expect(command("banking.import.stage")).toBeDefined());
    expect(command("banking.import.stage")!.payload).toMatchObject({
      source_kind: "OFX",
      parser_name: "ofx",
      parser_version: 1,
      mapping: {},
      content: bytesOf(text),
    });
  });
});

async function reachReview(user: ReturnType<typeof userEvent.setup>) {
  const dialog = await chooseFile(
    new File(["Date,Memo,Amount\n"], "march.csv", { type: "text/csv" }),
  );
  await waitFor(() =>
    expect(
      within(dialog).getByRole("combobox", { name: /Which column is the amount/ }),
    ).toHaveTextContent("Amount"),
  );
  await user.click(within(dialog).getByRole("button", { name: "Check file" }));
  return screen.findByRole("dialog", { name: "Check the lines" });
}

describe("ImportDialog: review before commit", () => {
  beforeEach(() => {
    stagedRows = [
      staged({ row_index: 0, description: "Coffee", amount: "4.5000" }),
      staged({
        row_index: 1,
        description: "Rent",
        amount: "900.0000",
        direction: "CREDIT",
      }),
      staged({
        row_index: 2,
        booking_date: null,
        amount: null,
        currency: null,
        direction: null,
        status: "MALFORMED",
        parse_error: "date does not match the chosen format",
      }),
      staged({ row_index: 3, status: "DUPLICATE", description: "Seen before" }),
    ];
  });

  it("shows counts, calls problems out in words, and commits only on the button", async () => {
    const user = userEvent.setup();
    renderDialog();
    const dialog = await reachReview(user);

    const ready = within(dialog).getAllByText("Ready to commit")[0]!;
    expect(ready.tagName).toBe("DT");
    expect(ready.nextElementSibling).toHaveTextContent("2");
    expect(within(dialog).getByText("Unreadable, skipped").nextElementSibling).toHaveTextContent(
      "1",
    );
    expect(
      within(dialog).getByText("Already imported, skipped").nextElementSibling,
    ).toHaveTextContent("1");
    expect(
      within(dialog).getByText("Skipped: date does not match the chosen format"),
    ).toBeInTheDocument();
    expect(within(dialog).getByText("Skipped: already imported")).toBeInTheDocument();
    expect(within(dialog).getAllByText("Ready to commit")).toHaveLength(3);
    expect(within(dialog).getByText("Money in")).toBeInTheDocument();
    // Nothing is committed until the person asks.
    expect(command("banking.import.commit")).toBeUndefined();

    await user.click(within(dialog).getByRole("button", { name: "Commit 2 lines" }));

    await waitFor(() => expect(command("banking.import.commit")).toBeDefined());
    expect(command("banking.import.commit")!.payload).toEqual({ import_id: "import-1" });
    expect(await screen.findByText("2 lines committed from march.csv")).toBeInTheDocument();
    expect(screen.getByText("1 row unreadable, skipped")).toBeInTheDocument();
    expect(screen.queryByText(/posted by your bank rules/)).toBeNull();
  });

  it("says how many lines the rules posted, once the commit answered", async () => {
    responses["banking.import.commit"] = () => {
      postedByRules = 1;
      return ok({ committed: 2, deduplicated: 0, malformed: 0 });
    };
    const user = userEvent.setup();
    renderDialog();
    const dialog = await reachReview(user);
    await user.click(within(dialog).getByRole("button", { name: "Commit 2 lines" }));
    expect(await screen.findByText("1 line posted by your bank rules")).toBeVisible();
  });

  it("keeps the review and shows an inline error when the commit is denied", async () => {
    responses["banking.import.commit"] = () =>
      json({
        receipt: { state: "DENIED", error_reason: "You cannot commit bank lines." },
        effects: [],
      });
    const user = userEvent.setup();
    renderDialog();
    const dialog = await reachReview(user);

    await user.click(within(dialog).getByRole("button", { name: "Commit 2 lines" }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "You cannot commit bank lines. Nothing was committed, so you can try again.",
    );
    expect(screen.queryByText(/lines? committed/)).not.toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Commit 2 lines" })).toBeEnabled();
  });

  it("disables the commit when every row has a problem", async () => {
    stagedRows = [
      staged({ row_index: 0, status: "MALFORMED", parse_error: "bad amount", amount: null }),
      staged({ row_index: 1, status: "DUPLICATE" }),
    ];
    const user = userEvent.setup();
    renderDialog();
    const dialog = await reachReview(user);

    expect(within(dialog).getByRole("button", { name: "Commit 0 lines" })).toBeDisabled();
    expect(within(dialog).getByText(/Nothing is ready to commit/)).toBeInTheDocument();
  });

  it("can narrow the list to skipped rows", async () => {
    const user = userEvent.setup();
    renderDialog();
    const dialog = await reachReview(user);

    await user.click(within(dialog).getByRole("button", { name: "Show only skipped rows" }));

    expect(within(dialog).queryByText("Coffee")).not.toBeInTheDocument();
    expect(within(dialog).getByText("Skipped: already imported")).toBeInTheDocument();
  });
});

describe("ImportDialog: changing columns after a check", () => {
  const text = "Date,Memo,Amount\n01/03/2026,Coffee,-4.50\n";
  const sha = (bytes: unknown) =>
    createHash("sha256")
      .update(Uint8Array.from(bytes as number[]))
      .digest("hex");

  it("re-stages the same bytes plus one trailing newline and commits only the new import", async () => {
    stagedRows = [staged({ row_index: 0 })];
    const user = userEvent.setup();
    renderDialog();
    const dialog = await chooseFile(new File([text], "march.csv", { type: "text/csv" }));
    await waitFor(() =>
      expect(
        within(dialog).getByRole("combobox", { name: /Which column is the amount/ }),
      ).toHaveTextContent("Amount"),
    );
    await user.click(within(dialog).getByRole("button", { name: "Check file" }));
    const review = await screen.findByRole("dialog", { name: "Check the lines" });

    await user.click(within(review).getByRole("button", { name: "Change columns" }));
    const setup = await screen.findByRole("dialog", { name: "Import a statement" });
    await user.click(within(setup).getByRole("combobox", { name: "Date format" }));
    await user.click(await screen.findByRole("option", { name: /day\/month\/year/ }));
    await user.click(within(setup).getByRole("button", { name: "Check file" }));
    const second = await screen.findByRole("dialog", { name: "Check the lines" });

    const stagesSent = commands.filter((c) => c.operation === "banking.import.stage");
    expect(stagesSent).toHaveLength(2);
    const [first, again] = stagesSent.map((c) => c.payload);
    const original = bytesOf(text);
    expect(first!.content).toEqual(original);
    expect(again!.content).toEqual([...original, 10]);
    expect((first!.mapping as Record<string, unknown>).date_format).toBe("%Y-%m-%d");
    expect((again!.mapping as Record<string, unknown>).date_format).toBe("%d/%m/%Y");
    expect(sha(again!.content)).not.toBe(sha(first!.content));

    await user.click(within(second).getByRole("button", { name: "Commit 1 line" }));
    await waitFor(() => expect(command("banking.import.commit")).toBeDefined());
    const commits = commands.filter((c) => c.operation === "banking.import.commit");
    expect(commits.map((c) => c.payload.import_id)).toEqual(["import-2"]);
  });

  it("adds one more newline for each further change", async () => {
    stagedRows = [staged({ row_index: 0 })];
    const user = userEvent.setup();
    renderDialog();
    const dialog = await chooseFile(new File([text], "march.csv", { type: "text/csv" }));
    await waitFor(() =>
      expect(
        within(dialog).getByRole("combobox", { name: /Which column is the amount/ }),
      ).toHaveTextContent("Amount"),
    );
    await user.click(within(dialog).getByRole("button", { name: "Check file" }));
    for (let i = 0; i < 2; i += 1) {
      const review = await screen.findByRole("dialog", { name: "Check the lines" });
      await user.click(within(review).getByRole("button", { name: "Change columns" }));
      const setup = await screen.findByRole("dialog", { name: "Import a statement" });
      await user.click(within(setup).getByRole("button", { name: "Check file" }));
    }
    await screen.findByRole("dialog", { name: "Check the lines" });
    const contents = commands
      .filter((c) => c.operation === "banking.import.stage")
      .map((c) => (c.payload.content as number[]).length - bytesOf(text).length);
    expect(contents).toEqual([0, 1, 2]);
  });

  it("appends the newline to the uploaded file on the evidence path", async () => {
    stagedRows = [staged({ row_index: 0 })];
    const user = userEvent.setup();
    renderDialog();
    const big = `Date,Memo,Amount\n${"2026-03-01,Coffee shop purchase,-4.50\n".repeat(300)}`;
    const size = new TextEncoder().encode(big).length;
    const dialog = await chooseFile(new File([big], "big.csv", { type: "text/csv" }));
    await waitFor(() =>
      expect(
        within(dialog).getByRole("combobox", { name: /Which column is the amount/ }),
      ).toHaveTextContent("Amount"),
    );
    await user.click(within(dialog).getByRole("button", { name: "Check file" }));
    const review = await screen.findByRole("dialog", { name: "Check the lines" });
    await user.click(within(review).getByRole("button", { name: "Change columns" }));
    const setup = await screen.findByRole("dialog", { name: "Import a statement" });
    await user.click(within(setup).getByRole("button", { name: "Check file" }));
    await screen.findByRole("dialog", { name: "Check the lines" });
    expect(uploadSizes).toEqual([size, size + 1]);
  });

  it("offers no column change for OFX files", async () => {
    stagedRows = [staged({ row_index: 0 })];
    const user = userEvent.setup();
    renderDialog();
    const dialog = await chooseFile(new File(["OFXHEADER:100\n<OFX></OFX>"], "export.ofx"));
    await within(dialog).findByRole("combobox", { name: "OFX version" });
    await user.click(within(dialog).getByRole("button", { name: "Check file" }));
    const review = await screen.findByRole("dialog", { name: "Check the lines" });
    expect(
      within(review).queryByRole("button", { name: "Change columns" }),
    ).not.toBeInTheDocument();
    expect(within(review).getByRole("button", { name: "Start over" })).toBeInTheDocument();
  });
});

describe("ImportDialog: failures", () => {
  it("stays on setup with the server's reason when staging is denied", async () => {
    responses["banking.import.stage"] = () =>
      json({
        receipt: { state: "FAILED", error_reason: "That statement was already staged." },
        effects: [],
      });
    const user = userEvent.setup();
    renderDialog();
    const dialog = await chooseFile(
      new File(["Date,Memo,Amount\n"], "march.csv", { type: "text/csv" }),
    );
    await waitFor(() =>
      expect(
        within(dialog).getByRole("combobox", { name: /Which column is the amount/ }),
      ).toHaveTextContent("Amount"),
    );

    await user.click(within(dialog).getByRole("button", { name: "Check file" }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "That statement was already staged.",
    );
    expect(command("banking.import.parse")).toBeUndefined();
    expect(screen.queryByRole("dialog", { name: "Check the lines" })).not.toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Try again" })).toBeInTheDocument();
  });
});

describe("ImportDialog: MT940 and CAMT.053", () => {
  const MT940 = ":20:EXMP\n:25:NL00\n:60F:C240304EUR10,00\n:62F:C240305EUR10,00\n-}";
  const CAMT =
    '<?xml version="1.0"?><Document xmlns="urn:iso:std:iso:20022:tech:xsd:camt.053.001.08"/>';
  const refuse = (reason: string) => () =>
    new Response(JSON.stringify({ error: { code: "FORBIDDEN", message: reason } }), {
      status: 403,
      headers: { "content-type": "application/json" },
    });

  it.each([
    ["march.txt", MT940, "MT940", "mt940"],
    ["march.xml", CAMT, "CAMT053", "camt053"],
  ])("reads %s as what it is and declares its parser", async (name, text, kind, parser) => {
    const user = userEvent.setup();
    renderDialog();
    const dialog = await chooseFile(new File([text], name));
    await waitFor(() =>
      expect(
        within(dialog).getByRole("radio", {
          name: kind === "MT940" ? "MT940 file" : "CAMT.053 file",
        }),
      ).toBeChecked(),
    );
    // Neither has columns to map nor a version to choose.
    expect(within(dialog).queryByRole("combobox", { name: /Delimiter|version/ })).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Check file" }));
    await screen.findByRole("dialog", { name: "Check the lines" });
    expect(command("banking.import.stage")!.payload).toEqual({
      bank_account_id: "bank-1",
      source_kind: kind,
      source_name: name,
      parser_name: parser,
      parser_version: 1,
      content: bytesOf(text),
      mapping: {},
      review: true,
    });
  });

  it("says when the lines do not add up to the bank's closing balance", async () => {
    stagedRows = [
      staged({ row_index: 1 }),
      staged({ row_index: 2, status: "MALFORMED", parse_error: "status:not_booked:PDNG" }),
    ];
    assumptions = ["balance_mismatch:statement1:expected:99999999999999999999.99:computed:60"];
    const user = userEvent.setup();
    renderDialog();
    const dialog = await chooseFile(new File([MT940], "march.sta"));
    // Nothing can be checked until the file has been read.
    await waitFor(() =>
      expect(within(dialog).getByRole("radio", { name: "MT940 file" })).toBeChecked(),
    );
    await user.click(within(dialog).getByRole("button", { name: "Check file" }));
    const review = await screen.findByRole("dialog", { name: "Check the lines" });
    expect(await within(review).findByRole("alert")).toHaveTextContent(
      "The lines come to ₹60.00, but the bank’s closing balance is ₹9,99,99,99,99,99,99,99,99,999.99.",
    );
    expect(within(review).getByText("Skipped: not booked by the bank yet")).toBeVisible();
    // The person decides: the lines can still go in.
    expect(within(review).getByRole("button", { name: "Commit 1 line" })).toBeEnabled();
  });

  it("says why a file was refused, and sends it afresh in another format", async () => {
    responses["banking.import.parse"] = refuse("camt053_xml_malformed");
    const user = userEvent.setup();
    renderDialog();
    const dialog = await chooseFile(new File([CAMT], "march.xml"));
    await waitFor(() =>
      expect(within(dialog).getByRole("radio", { name: "CAMT.053 file" })).toBeChecked(),
    );
    await user.click(within(dialog).getByRole("button", { name: "Check file" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "This is not a CAMT.053 file. Check the import format.",
    );
    // The same file in the same format is the same import.
    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() =>
      expect(commands.filter((c) => c.operation === "banking.import.stage")).toHaveLength(2),
    );
    await within(dialog).findByRole("alert");
    delete responses["banking.import.parse"];
    await user.click(within(dialog).getByRole("radio", { name: "MT940 file" }));
    await user.click(within(dialog).getByRole("button", { name: "Check file" }));
    await screen.findByRole("dialog", { name: "Check the lines" });
    const sent = commands
      .filter((c) => c.operation === "banking.import.stage")
      .map((c) => [c.payload.source_kind, (c.payload.content as number[]).length]);
    const size = bytesOf(CAMT).length;
    expect(sent).toEqual([
      ["CAMT053", size],
      ["CAMT053", size],
      ["MT940", size + 1],
    ]);
  });
});
