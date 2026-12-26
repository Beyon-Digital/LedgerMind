import { TextDecoder, TextEncoder } from "node:util";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  configureClientEnvironment,
  importReviewedStatement,
  type StatementSource,
} from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { StatementReview } from "./StatementReview";

const TENANT = "tenant-statement-review";
const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const fields = (amount: unknown = "9007199254740993.1234") => ({
  suggestions: {
    statement: {
      account_reference: "Ending 1234",
      transactions: [
        {
          date: "2026-10-01",
          description: 'Customer "invoice", paid',
          reference: "REF-1",
          amount,
          currency: "INR",
          source_page: 2,
        },
        {
          date: "2026-10-02",
          description: "Bank fee",
          reference: "FEE-1",
          amount: "-0.1000",
          currency: "INR",
        },
      ],
    },
  },
});
let clients: QueryClient[];
let commands: { operation: string; payload: Record<string, unknown>; key: string }[];
let failStage: boolean;
let uploads: number;

beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  clients = [];
  commands = [];
  failStage = false;
  uploads = 0;
  vi.stubGlobal("TextEncoder", TextEncoder);
  vi.stubGlobal("TextDecoder", TextDecoder);
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "review-token",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const path = new URL(String(input)).pathname;
      if (path === "/api/v1/media") {
        uploads += 1;
        return json({
          object: {
            id: "csv-media-1",
            bucket: "media",
            object_key: "reviewed.csv",
            checksum_sha256: "a".repeat(64),
            size_bytes: 20000,
            content_type: "text/csv",
          },
        });
      }
      if (path.endsWith("/banking/list_accounts")) return json({ ok: true, data: { items: [] } });
      if (path.endsWith("/treasury/list_cash_accounts"))
        return json({
          ok: true,
          data: {
            cash_accounts: [
              {
                cash_account_id: "cash-1",
                bank_account_id: "bank-1",
                cash_key: "Operating bank",
                currency: "INR",
              },
            ],
          },
        });
      if (path.includes("/commands/")) {
        const operation = path.slice(path.lastIndexOf("/") + 1);
        const body = JSON.parse(String(init.body)) as {
          payload: Record<string, unknown>;
          idempotency_key: string;
        };
        commands.push({ operation, payload: body.payload, key: body.idempotency_key });
        if (operation === "banking.import.stage" && failStage)
          return json(
            { error: { code: "IMPORT_REJECTED", reason: "Statement needs correction" } },
            400,
          );
        return json({
          receipt: {
            result:
              operation === "banking.import.stage"
                ? { import_id: "import-1" }
                : operation === "evidence.register"
                  ? { evidence_id: "csv-evidence-1" }
                  : {},
          },
          effects: [],
        });
      }
      throw new Error(`Unexpected transport call: ${path}`);
    }) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  clients.forEach((client) => client.clear());
  clearWorkspace();
  vi.unstubAllGlobals();
});
function mount(props: Partial<React.ComponentProps<typeof StatementReview>> = {}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  const renderReview = (patch: Partial<React.ComponentProps<typeof StatementReview>> = {}) => (
    <QueryClientProvider client={client}>
      <StatementReview
        evidenceId="evidence-1"
        tenant={TENANT}
        runId="run-1"
        bookId="book-1"
        fields={fields()}
        {...props}
        {...patch}
      />
    </QueryClientProvider>
  );
  const view = render(renderReview());
  return {
    ...view,
    rerenderReview: (patch: Partial<React.ComponentProps<typeof StatementReview>>) =>
      view.rerender(renderReview(patch)),
  };
}
async function selectAccountAndReview() {
  await screen.findByRole("option", { name: /Operating bank/ });
  fireEvent.change(screen.getByRole("combobox", { name: "Import to bank account" }), {
    target: { value: "bank-1" },
  });
  fireEvent.click(screen.getByRole("checkbox", { name: /I checked rows/ }));
}
const csvOf = (command: { payload: Record<string, unknown> }) =>
  new TextDecoder().decode(Uint8Array.from(command.payload.content as number[]));

describe("statement review through the canonical shared importer", () => {
  it("requires a destination and human review before importing exact signed values", async () => {
    mount();
    const button = await screen.findByRole("button", { name: "Import reviewed transactions" });
    expect(button).toBeDisabled();
    fireEvent.click(screen.getByRole("checkbox", { name: /I checked rows/ }));
    expect(button).toBeDisabled();
    await screen.findByRole("option", { name: /Operating bank/ });
    fireEvent.change(screen.getByRole("combobox", { name: "Import to bank account" }), {
      target: { value: "bank-1" },
    });
    expect(screen.getByRole("checkbox")).not.toBeChecked();
    expect(button).toBeDisabled();
    fireEvent.click(screen.getByRole("checkbox"));
    expect(button).toBeEnabled();
    fireEvent.click(button);
    expect(await screen.findByRole("button", { name: "Open Banking" })).toBeEnabled();
    expect(commands.map((command) => command.operation)).toEqual([
      "banking.import.stage",
      "banking.import.parse",
      "banking.import.commit",
    ]);
    expect(csvOf(commands[0]!)).toContain('"9007199254740993.1234"');
    expect(csvOf(commands[0]!)).toContain('"-0.1000"');
    expect(csvOf(commands[0]!)).toContain('"Customer ""invoice"", paid"');
    expect(commands[0]!.payload).toMatchObject({
      bank_account_id: "bank-1",
      source_kind: "CSV",
      mapping: {
        source_evidence_id: "evidence-1",
        extraction_run_id: "run-1",
        amount_mode: "SIGNED",
      },
    });
    expect(screen.getByRole("status")).toHaveTextContent("Transactions imported");
  });

  it.each([{ runId: undefined }, { bookId: null }])(
    "blocks import when source or book identity is missing: %j",
    async (props) => {
      mount(props);
      if (props.bookId === null) {
        fireEvent.click(await screen.findByRole("checkbox", { name: /I checked rows/ }));
      } else {
        await selectAccountAndReview();
      }
      expect(screen.getByRole("button", { name: "Import reviewed transactions" })).toBeDisabled();
      expect(commands).toHaveLength(0);
    },
  );

  it("keeps malformed transaction amounts visible and blocks network import until corrected", async () => {
    mount({ fields: fields(12.34) });
    const amount = await screen.findByRole("textbox", { name: "Transaction 1 amount" });
    expect(amount).toHaveValue("");
    await selectAccountAndReview();
    fireEvent.click(screen.getByRole("button", { name: "Import reviewed transactions" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("transaction 1");
    expect(commands).toHaveLength(0);
    fireEvent.change(amount, { target: { value: "12.3400" } });
    expect(screen.getByRole("checkbox")).not.toBeChecked();
    fireEvent.click(screen.getByRole("checkbox"));
    fireEvent.click(screen.getByRole("button", { name: "Import reviewed transactions" }));
    await screen.findByRole("button", { name: "Open Banking" });
    expect(csvOf(commands[0]!)).toContain('"12.3400"');
  });

  it("pins reviewed rows and their original extraction run when late suggestions arrive", async () => {
    const onSourceRunChange = vi.fn();
    const view = mount({ onSourceRunChange });
    await selectAccountAndReview();
    view.rerenderReview({ fields: fields("44.0000"), runId: "run-later" });
    expect(screen.getByRole("textbox", { name: "Transaction 1 amount" })).toHaveValue(
      "9007199254740993.1234",
    );
    expect(onSourceRunChange).toHaveBeenLastCalledWith("run-1");
    fireEvent.click(screen.getByRole("button", { name: "Import reviewed transactions" }));
    await screen.findByRole("button", { name: "Open Banking" });
    expect(commands[0]!.payload).toMatchObject({ mapping: { extraction_run_id: "run-1" } });
    expect(csvOf(commands[0]!)).toContain('"9007199254740993.1234"');
  });

  it("retains edited rows after a failed import and reuses the same command identity on retry", async () => {
    failStage = true;
    mount();
    const amount = await screen.findByRole("textbox", { name: "Transaction 1 amount" });
    fireEvent.change(amount, { target: { value: "12.3400" } });
    await selectAccountAndReview();
    fireEvent.click(screen.getByRole("button", { name: "Import reviewed transactions" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Statement needs correction");
    expect(amount).toHaveValue("12.3400");
    expect(commands.map((command) => command.operation)).toEqual(["banking.import.stage"]);
    failStage = false;
    fireEvent.click(screen.getByRole("button", { name: "Import reviewed transactions" }));
    await screen.findByRole("button", { name: "Open Banking" });
    expect(commands[0]!.key).toBe(commands[1]!.key);
    expect(commands[0]!.payload).toEqual(commands[1]!.payload);
  });
  it("reuses prepared media and evidence after a large statement import fails", async () => {
    const rows = Array.from({ length: 60 }, (_, index) => ({
      date: "2026-10-01",
      description: `Reviewed transaction ${index}: ${"source context ".repeat(20)}`,
      reference: `REF-${index}`,
      amount: "0.1000",
      currency: "INR",
    }));
    const identity = {
      evidenceId: "original-evidence",
      runId: "original-run",
      bankAccountId: "bank-1",
      bookId: "book-1",
      rows,
    };
    let prepared: StatementSource | undefined;
    const onPrepared = (source: StatementSource) => {
      prepared = source;
    };
    failStage = true;
    await expect(importReviewedStatement({ ...identity, onPrepared })).rejects.toThrow(
      "Statement needs correction",
    );
    expect(uploads).toBe(1);
    expect(prepared).toMatchObject({ evidenceId: "csv-evidence-1", media: { id: "csv-media-1" } });
    const originalStage = commands.find((command) => command.operation === "banking.import.stage");
    expect(originalStage?.payload).toMatchObject({
      evidence_id: "csv-evidence-1",
      mapping: { source_evidence_id: "original-evidence", extraction_run_id: "original-run" },
    });
    expect(originalStage?.payload).not.toHaveProperty("content");
    failStage = false;
    await expect(importReviewedStatement({ ...identity, prepared, onPrepared })).resolves.toBe(
      "import-1",
    );
    expect(uploads).toBe(1);
    expect(commands.filter((command) => command.operation === "evidence.register")).toHaveLength(1);
    const stages = commands.filter((command) => command.operation === "banking.import.stage");
    expect(stages).toHaveLength(2);
    expect(stages[0]?.key).toBe(stages[1]?.key);
    expect(stages[0]?.payload).toEqual(stages[1]?.payload);
  });
});
