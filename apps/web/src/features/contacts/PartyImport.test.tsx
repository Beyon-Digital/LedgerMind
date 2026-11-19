import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import type { ImportPreview } from "../suite/api";
import { PartyBulkDialog, bulkPatch } from "./PartyBulkDialog";
import { PartyImportDialog, importable } from "./PartyImportDialog";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

const PREVIEW: ImportPreview = {
  counts: { create: 1, update: 2, duplicate: 1, invalid: 1 },
  items: [
    {
      row: 2,
      name: "Acme",
      action: "create",
      party_id: null,
      row_version: null,
      matched_name: null,
      changes: [],
      errors: [],
      warnings: [],
    },
    {
      row: 3,
      name: "Bright",
      action: "update",
      party_id: "p-b",
      row_version: 4,
      matched_name: "Bright Supplies",
      changes: ["email", "credit limit"],
      errors: [],
      warnings: [],
    },
    {
      row: 4,
      name: "Same Co",
      action: "update",
      party_id: "p-s",
      row_version: 2,
      matched_name: "Same Co",
      changes: [],
      errors: [],
      warnings: [],
    },
    {
      row: 5,
      name: "Twin",
      action: "duplicate",
      party_id: null,
      row_version: null,
      matched_name: null,
      changes: [],
      errors: ["Matches two records by tax number."],
      warnings: [],
    },
    {
      row: 6,
      name: "",
      action: "invalid",
      party_id: null,
      row_version: null,
      matched_name: null,
      changes: [],
      errors: ["Name is required."],
      warnings: [],
    },
  ],
};

interface Sent {
  path: string;
  body: Record<string, unknown>;
}
let sent: Sent[];

beforeEach(() => {
  sent = [];
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const body = init.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {};
      sent.push({ path: url.pathname, body });
      if (url.pathname.endsWith("/preview_party_import")) return json({ ok: true, data: PREVIEW });
      if (url.pathname.endsWith("/list_payment_terms"))
        return json({
          ok: true,
          data: {
            items: [{ payment_terms_id: "t30", code: "NET30", label: "Net 30", due_days: 30 }],
          },
        });
      if (url.pathname.endsWith("/commercial.party.import_rows"))
        return json({
          receipt: { state: "SUCCEEDED", result: { created: 1, updated: 1, unchanged: 0 } },
          effects: [],
        });
      if (url.pathname.endsWith("/commercial.party.bulk_update"))
        return json({
          receipt: {
            state: "SUCCEEDED",
            result: { updated: ["p1"], skipped: [{ party_id: "p2", reason: "version_conflict" }] },
          },
          effects: [],
        });
      throw new Error(`Unexpected call: ${url.pathname}`);
    }) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function wrap(node: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(<QueryClientProvider client={client}>{node}</QueryClientProvider>);
}

describe("PartyImportDialog", () => {
  it("only create and changing update rows are importable", () => {
    expect(PREVIEW.items.map(importable)).toEqual([true, true, false, false, false]);
  });

  it("previews without writing, then imports exactly the ticked rows", async () => {
    const user = userEvent.setup();
    wrap(<PartyImportDialog kind="CUSTOMER" open onOpenChange={() => undefined} />);
    const file = new File(["name,email\nAcme,a@acme.test\nBright,b@bright.test\n"], "parties.csv", {
      type: "text/csv",
    });
    await user.upload(await screen.findByLabelText("CSV file"), file);

    expect(await screen.findByText(/to update,/)).toBeTruthy();
    // The preview posted the parsed rows and nothing else was called.
    expect(sent).toHaveLength(1);
    expect(sent[0]?.path).toMatch(/preview_party_import$/);
    expect((sent[0]?.body.rows as unknown[]).length).toBe(2);

    expect(screen.getByText("Changes Bright Supplies: email, credit limit")).toBeTruthy();
    expect(screen.getByText("Already up to date: Same Co")).toBeTruthy();
    expect(screen.getByText("Matches two records by tax number.")).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: /row 5/ })).toHaveProperty("disabled", true);
    expect(screen.getByRole("checkbox", { name: /row 4/ })).toHaveProperty("disabled", true);

    // Untick the update; only the new record remains.
    await user.click(screen.getByRole("checkbox", { name: /row 3/ }));
    await user.click(screen.getByRole("button", { name: "Import 1 record" }));
    await waitFor(() => expect(sent).toHaveLength(2));
    const rows = sent[1]?.body.payload as { rows: Array<Record<string, unknown>> };
    expect(rows.rows).toHaveLength(1);
    expect(rows.rows[0]).toMatchObject({
      row: 2,
      action: "create",
      name: "Acme",
      email: "a@acme.test",
    });
    expect(await screen.findByText(/Imported/)).toBeTruthy();
  });

  it("explains a file with no name column and never calls the server", async () => {
    const user = userEvent.setup();
    wrap(<PartyImportDialog kind="VENDOR" open onOpenChange={() => undefined} />);
    await user.upload(
      await screen.findByLabelText("CSV file"),
      new File(["email\nx@y.z\n"], "bad.csv", { type: "text/csv" }),
    );
    expect(await screen.findByText(/needs a "name" column/)).toBeTruthy();
    expect(sent).toHaveLength(0);
  });
});

describe("PartyBulkDialog", () => {
  it("sends only what was changed, for every selected party", async () => {
    expect(
      bulkPatch({
        status: "__keep",
        addRole: "__keep",
        removeRole: "__keep",
        terms: "__keep",
        currency: "__keep",
        treatment: "__keep",
      }),
    ).toEqual({});
    const user = userEvent.setup();
    wrap(
      <PartyBulkDialog
        open
        onOpenChange={() => undefined}
        parties={[
          { party_id: "p1", row_version: 3 },
          { party_id: "p2", row_version: 9 },
        ]}
      />,
    );
    expect(await screen.findByRole("heading", { name: "Edit 2 records" })).toBeTruthy();
    const save = screen.getByRole("button", { name: "Change 2 records" });
    expect(save).toHaveProperty("disabled", true);
    await user.click(screen.getByRole("combobox", { name: "Status" }));
    await user.click(await screen.findByRole("option", { name: "Inactive" }));
    await user.click(screen.getByRole("button", { name: "Change 2 records" }));
    await waitFor(() => expect(sent.some((s) => s.path.endsWith("bulk_update"))).toBe(true));
    const call = sent.find((s) => s.path.endsWith("bulk_update"));
    const payload = call?.body.payload as Record<string, unknown>;
    expect(payload.status).toBe("INACTIVE");
    expect(payload.parties).toEqual([
      { party_id: "p1", expected_version: 3 },
      { party_id: "p2", expected_version: 9 },
    ]);
    expect(Object.keys(payload).sort()).toEqual(["parties", "status"]);
    const done = await screen.findByRole("status");
    expect(within(done).getByText(/skipped because they changed/)).toBeTruthy();
  });
});
