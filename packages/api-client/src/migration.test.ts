import { readFileSync } from "node:fs";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import {
  IMPORT_FIELD_LABELS,
  IMPORT_ROLE_LABELS,
  confirmedSettings,
  importBusy,
  importEditable,
  migrationApi,
  type ImportFile,
} from "./migration";

interface Sent {
  method: string;
  path: string;
  body: unknown;
}

let sent: Sent[];
let answers: unknown[];

beforeEach(() => {
  sent = [];
  answers = [];
  configureClientEnvironment({
    apiBaseUrl: "https://ledger.example",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-open",
    fetchImpl: vi.fn(
      async (input: RequestInfo | URL, init: RequestInit = {}) => {
        const url = new URL(String(input));
        sent.push({
          method: init.method ?? "GET",
          path:
            url.pathname.replace("/api/v2/finance/imports", "") + url.search,
          body: typeof init.body === "string" ? JSON.parse(init.body) : null,
        });
        return new Response(
          JSON.stringify({ ok: true, data: answers.shift() ?? {} }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      },
    ) as typeof fetch,
  });
});
afterEach(resetClientEnvironment);

const FILE: ImportFile = {
  id: "f1",
  name: "tb.csv",
  role: "trial_balance",
  state: "read",
  confirmed: false,
  rows: 2,
  fields: ["name", "debit", "credit"],
  layout: {
    heading_row: 5,
    headings: ["Account", "Debit", "Credit"],
    sample: [["Cash", "5.00", ""]],
    suggested: { name: 0, debit: 1, credit: 2 },
    date_order: "day",
  },
  settings: {},
  problems: [],
  skipped: [],
};

const rust = (file: string) =>
  readFileSync(
    new URL(
      `../../../apps/core/src/finance/client_import/${file}`,
      import.meta.url,
    ),
    "utf8",
  );
const snake = (name: string) =>
  name.replace(/(?!^)[A-Z]/g, (letter) => `_${letter}`).toLowerCase();

describe("client migration", () => {
  it("goes from files to a posted batch and back", async () => {
    answers = [
      { id: "i1", files: [] },
      { id: "i1", files: [FILE] },
      {},
      { digest: "d1", can_post: true },
    ];
    await migrationApi.create("tally", "2026-03-31");
    await migrationApi.addFile("i1", "m1", "masters");
    await migrationApi.setFile("i1", "f1", confirmedSettings(FILE), true);
    const review = await migrationApi.review("i1");
    await migrationApi.post("i1", review.digest);
    await migrationApi.reverse("i1", "Wrong date");
    expect(sent).toEqual([
      {
        method: "POST",
        path: "",
        body: { source: "tally", as_of_date: "2026-03-31" },
      },
      {
        method: "POST",
        path: "/i1/files",
        body: { media_id: "m1", role: "masters" },
      },
      {
        method: "POST",
        path: "/i1/files/f1",
        body: {
          settings: {
            columns: { name: 0, debit: 1, credit: 2 },
            date_order: "day",
          },
          confirmed: true,
        },
      },
      { method: "GET", path: "/i1/review", body: null },
      { method: "POST", path: "/i1/post", body: { digest: "d1" } },
      { method: "POST", path: "/i1/reverse", body: { reason: "Wrong date" } },
    ]);
  });

  it("pages the long lists and sends choices by key", async () => {
    await migrationApi.reviewList("i1", "accounts", { new: true, limit: 50 });
    await migrationApi.reviewList("i1", "bills");
    await migrationApi.choose("i1", {
      accounts: { "#6010": { action: "use", number: "6100" }, rent: null },
    });
    expect(sent.map((call) => call.path)).toEqual([
      "/i1/review/accounts?new=true&limit=50",
      "/i1/review/bills",
      "/i1/choices",
    ]);
    expect(sent[2]?.body).toEqual({
      accounts: { "#6010": { action: "use", number: "6100" }, rent: null },
    });
  });

  it("keeps a person's columns over the suggestion", () => {
    const chosen = { ...FILE, settings: { columns: { name: 2, balance: 1 } } };
    expect(confirmedSettings(chosen).columns).toEqual({ name: 2, balance: 1 });
    expect(confirmedSettings({ ...FILE, layout: {} })).toEqual({
      columns: {},
      date_order: null,
    });
  });

  it("knows when to ask again and when it can be changed", () => {
    expect(importBusy({ state: "posting" })).toBe(true);
    expect(importBusy({ state: "open", files: [{ state: "waiting" }] })).toBe(
      true,
    );
    expect(importBusy({ state: "open", files: [FILE] })).toBe(false);
    expect(importBusy({ state: "posted", files: 3 })).toBe(false);
    expect(importEditable({ state: "reversed" })).toBe(true);
    expect(importEditable({ state: "posted" })).toBe(false);
  });

  it("has words for exactly the server's columns and kinds of file", () => {
    const variants = (source: string, name: string) => {
      const body = source.split(`pub enum ${name} {`)[1]?.split("\n}")[0] ?? "";
      return [...body.matchAll(/^ {4}([A-Z][A-Za-z]+),$/gm)].map((match) =>
        snake(match[1] ?? ""),
      );
    };
    expect(Object.keys(IMPORT_FIELD_LABELS)).toEqual(
      variants(rust("table.rs"), "Field"),
    );
    expect(Object.keys(IMPORT_ROLE_LABELS)).toEqual(
      variants(rust("mod.rs"), "Role"),
    );
  });
});
