import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { ClaimsListPage } from "./ClaimsListPage";

const TENANT = "expenses-tenant";
const BOOK = "book-1";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

function claim(over: Record<string, unknown> = {}) {
  return {
    claim_id: "claim-1",
    employee_party_id: "emp-1",
    employee_name: "Asha Rao",
    claim_reference: "EXP-2026-1001",
    report_date: "2026-11-10",
    currency: "INR",
    lifecycle: "DRAFT",
    duplicate_state: "NONE",
    personal_total: "1250.0000",
    card_total: "0.0000",
    mileage_total: "0.0000",
    line_count: 2,
    approval_id: null,
    planned_accounting_date: null,
    row_version: 1,
    created_at: "2026-11-10T09:00:00+00:00",
    ...over,
  };
}

const receipt = (state: string, extra: Record<string, unknown> = {}) => ({
  receipt: { state, result: {}, ...extra },
  effects: [],
});

type Handler = (
  path: string,
  init: RequestInit,
  url: URL,
) => Response | Promise<Response | null> | null;
let handler: Handler;
let calls: { path: string; url: URL; body: Record<string, unknown> | null }[];
let client: QueryClient;

function mount() {
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <ClaimsListPage />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  calls = [];
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const body = typeof init.body === "string" ? JSON.parse(init.body) : null;
      calls.push({ path: url.pathname, url, body });
      if (url.pathname.endsWith("/context/active_primary_book"))
        return json({ ok: true, data: BOOK });
      const custom = await handler(url.pathname, init, url);
      if (custom) return custom;
      throw new Error(`Unexpected transport call: ${url.pathname}`);
    }),
  });
});

afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const listOf = (items: unknown[], next: string | null = null) =>
  json({ ok: true, data: { items, next_cursor: next } });
const commandCalls = (op: string) => calls.filter((c) => c.path.endsWith(`/commands/${op}`));

describe("claims list", () => {
  it("shows claimant, reference, totals and the lifecycle in words", async () => {
    handler = (path) =>
      path.endsWith("/expenses/list_claims")
        ? listOf([
            claim(),
            claim({
              claim_id: "claim-2",
              employee_name: "Dev Patel",
              lifecycle: "POSTED",
              personal_total: "300.0000",
              card_total: "90.0000",
            }),
          ])
        : null;
    mount();
    const rows = await screen.findAllByTestId("list-row");
    expect(rows).toHaveLength(2);
    expect(within(rows[0]!).getByText("Asha Rao")).toBeVisible();
    expect(within(rows[0]!).getByText(/EXP-2026-1001/)).toBeVisible();
    expect(within(rows[0]!).getByText("₹1,250.00")).toBeVisible();
    expect(within(rows[0]!).getByText("Draft")).toBeVisible();
    // Card spend appears separately and only when it is not zero.
    expect(within(rows[0]!).queryByText(/card INR/)).toBeNull();
    expect(within(rows[1]!).getByText("card ₹90.00")).toBeVisible();
    expect(within(rows[1]!).getByText("Posted")).toBeVisible();
    expect(rows[0]!.textContent).not.toContain("claim-1");
  });

  it("shows a loading skeleton, then an empty state with one action", async () => {
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => (release = resolve));
    handler = async (path) => {
      if (!path.endsWith("/expenses/list_claims")) return null;
      await gate;
      return listOf([]);
    };
    mount();
    expect(screen.getByRole("status", { name: "Loading claims" })).toBeInTheDocument();
    release();
    expect(await screen.findByText("No expense claims yet.")).toBeVisible();
    const empty = document.querySelector('[data-slot="empty-state"]') as HTMLElement;
    expect(within(empty).getByRole("button", { name: "New claim" })).toBeVisible();
  });

  it("shows an inline error and recovers on retry", async () => {
    let fail = true;
    handler = (path) => {
      if (!path.endsWith("/expenses/list_claims")) return null;
      return fail ? json({ detail: "The claims service is unavailable." }, 500) : listOf([claim()]);
    };
    mount();
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/Couldn't load claims/);
    fail = false;
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Asha Rao")).toBeVisible();
  });

  it("filters by status and pages with Show more using the cursor", async () => {
    const user = userEvent.setup();
    handler = (path, _init, url) => {
      if (!path.endsWith("/expenses/list_claims")) return null;
      const cursor = url.searchParams.get("cursor");
      if (url.searchParams.get("lifecycle") === "APPROVED") {
        return listOf([claim({ claim_id: "claim-9", lifecycle: "APPROVED" })]);
      }
      if (cursor === "next-1")
        return listOf([claim({ claim_id: "claim-3", employee_name: "Lee" })]);
      return listOf([claim()], "next-1");
    };
    mount();
    await screen.findByText("Asha Rao");
    await user.click(screen.getByRole("button", { name: "Show more" }));
    expect(await screen.findByText("Lee")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();

    await user.click(screen.getByRole("combobox", { name: "Status" }));
    await user.click(await screen.findByRole("option", { name: "Approved" }));
    await waitFor(() =>
      expect(calls.some((c) => c.url.searchParams.get("lifecycle") === "APPROVED")).toBe(true),
    );
    expect(await screen.findByText("Approved", { selector: '[data-slot="badge"]' })).toBeVisible();
  });
});

it("asks the server for the order chosen", async () => {
  handler = (path) => (path.endsWith("/expenses/list_claims") ? listOf([claim()], "next-1") : null);
  mount();
  const heading = await screen.findByRole("columnheader", { name: "Amount" });
  await userEvent.click(within(heading).getByRole("button"));
  await waitFor(() =>
    expect(calls.some((c) => c.url.searchParams.get("sort") === "amount")).toBe(true),
  );
  expect(heading).toHaveAttribute("aria-sort", "descending");
  // The rest is not loaded to sort it here.
  expect(calls.some((c) => c.url.searchParams.get("cursor"))).toBe(false);
});

describe("many claims at once", () => {
  it("posts one command per claim at that step and says which was refused and why", async () => {
    const user = userEvent.setup();
    handler = (path, init) => {
      if (path.endsWith("/expenses/list_claims"))
        return listOf([
          claim({ claim_id: "a", employee_name: "Asha Rao" }),
          claim({ claim_id: "b", employee_name: "Dev Patel" }),
          claim({ claim_id: "c", lifecycle: "POSTED" }),
        ]);
      if (path.endsWith("/commands/expenses.claim.submit")) {
        const id = JSON.parse(String(init.body)).payload.claim_id;
        return json(
          id === "a"
            ? receipt("SUCCEEDED")
            : receipt("DENIED", { error_code: "POLICY_DENY", error_reason: "rule 7 blocked" }),
        );
      }
      return null;
    };
    mount();
    await user.click(await screen.findByRole("checkbox", { name: "Select all expense claims" }));
    await user.click(screen.getByRole("button", { name: "Submit 2" }));
    const confirm = within(screen.getByRole("dialog", { name: "Submit 2 claims?" }));
    expect(confirm.getByText("2 of the 3 selected.")).toBeVisible();
    await user.click(confirm.getByRole("button", { name: "Submit" }));
    const dialog = await screen.findByRole("dialog", { name: "1 claim submitted, 1 not" });
    expect(within(dialog).getByRole("listitem")).toHaveTextContent(
      "Dev Patel EXP-2026-1001Your approval rules didn't allow this claim to be submitted.",
    );
    const sent = commandCalls("expenses.claim.submit");
    expect(sent.map((c) => c.body!.payload)).toMatchObject([{ claim_id: "a" }, { claim_id: "b" }]);
    // Each is its own command: no two share a key.
    expect(new Set(sent.map((c) => c.body!.idempotency_key)).size).toBe(2);
  });

  it("will not cancel without a reason", async () => {
    const user = userEvent.setup();
    handler = (path) => {
      if (path.endsWith("/expenses/list_claims")) return listOf([claim()]);
      if (path.endsWith("/commands/expenses.claim.cancel")) return json(receipt("SUCCEEDED"));
      return null;
    };
    mount();
    await user.click(await screen.findByRole("checkbox", { name: /^Select Asha Rao/ }));
    await user.click(screen.getByRole("button", { name: "Cancel claim 1" }));
    const dialog = within(screen.getByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "Cancel claim" }));
    expect(dialog.getByText("Say why.")).toBeVisible();
    await user.type(dialog.getByLabelText(/Reason/), "Entered twice");
    await user.click(dialog.getByRole("button", { name: "Cancel claim" }));
    await waitFor(() => expect(commandCalls("expenses.claim.cancel")).toHaveLength(1));
    expect(commandCalls("expenses.claim.cancel")[0]!.body!.payload).toEqual({
      claim_id: "claim-1",
      reason: "Entered twice",
    });
  });
});

describe("review actions", () => {
  it("offers only the actions that fit each lifecycle", async () => {
    handler = (path) =>
      path.endsWith("/expenses/list_claims")
        ? listOf([
            claim({ claim_id: "a", lifecycle: "DRAFT" }),
            claim({ claim_id: "b", lifecycle: "SUBMITTED" }),
            claim({ claim_id: "c", lifecycle: "APPROVED" }),
            claim({ claim_id: "d", lifecycle: "POSTED" }),
          ])
        : null;
    mount();
    const rows = await screen.findAllByTestId("list-row");
    const names = (row: HTMLElement) =>
      within(row)
        .queryAllByRole("button")
        .map((b) => b.textContent);
    expect(names(rows[0]!)).toEqual(["Submit", "Cancel"]);
    expect(names(rows[1]!)).toEqual(["Approve", "Reject"]);
    expect(names(rows[2]!)).toEqual(["Post"]);
    expect(names(rows[3]!)).toEqual([]);
  });

  it("submits a draft against the default policy set", async () => {
    const user = userEvent.setup();
    handler = (path) => {
      if (path.endsWith("/expenses/list_claims")) return listOf([claim()]);
      if (path.endsWith("/commands/expenses.claim.submit")) return json(receipt("SUCCEEDED"));
      return null;
    };
    mount();
    await user.click(await screen.findByRole("button", { name: "Submit" }));
    await waitFor(() => expect(commandCalls("expenses.claim.submit")).toHaveLength(1));
    expect(commandCalls("expenses.claim.submit")[0]!.body!.payload).toEqual({
      claim_id: "claim-1",
      policy_set_name: "default",
      accounting_date: "2026-11-10",
    });
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows a policy denial inline, never as success", async () => {
    const user = userEvent.setup();
    handler = (path) => {
      if (path.endsWith("/expenses/list_claims")) return listOf([claim()]);
      if (path.endsWith("/commands/expenses.claim.submit"))
        return json(
          receipt("DENIED", { error_code: "POLICY_DENY", error_reason: "rule 7 blocked" }),
        );
      return null;
    };
    mount();
    await user.click(await screen.findByRole("button", { name: "Submit" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Your approval rules didn't allow this claim to be submitted.");
    expect(alert).not.toHaveTextContent("POLICY_DENY");
    // The claim is still a draft and can still be acted on.
    expect(screen.getByRole("button", { name: "Submit" })).toBeEnabled();
  });

  it("approves a submitted claim", async () => {
    const user = userEvent.setup();
    handler = (path) => {
      if (path.endsWith("/expenses/list_claims"))
        return listOf([claim({ lifecycle: "SUBMITTED" })]);
      if (path.endsWith("/commands/expenses.claim.decide")) return json(receipt("SUCCEEDED"));
      return null;
    };
    mount();
    await user.click(await screen.findByRole("button", { name: "Approve" }));
    await waitFor(() => expect(commandCalls("expenses.claim.decide")).toHaveLength(1));
    expect(commandCalls("expenses.claim.decide")[0]!.body!.payload).toEqual({
      claim_id: "claim-1",
      decision: "APPROVE",
    });
  });

  it("asks before rejecting, and rejects with the reason", async () => {
    const user = userEvent.setup();
    handler = (path) => {
      if (path.endsWith("/expenses/list_claims"))
        return listOf([claim({ lifecycle: "SUBMITTED" })]);
      if (path.endsWith("/commands/expenses.claim.decide")) return json(receipt("SUCCEEDED"));
      return null;
    };
    mount();
    await user.click(await screen.findByRole("button", { name: "Reject" }));
    const dialog = await screen.findByRole("dialog", { name: "Reject this claim" });
    expect(commandCalls("expenses.claim.decide")).toHaveLength(0);
    await user.type(within(dialog).getByRole("textbox", { name: /Reason/ }), "Receipt is missing");
    await user.click(within(dialog).getByRole("button", { name: "Reject claim" }));
    await waitFor(() => expect(commandCalls("expenses.claim.decide")).toHaveLength(1));
    expect(commandCalls("expenses.claim.decide")[0]!.body!.payload).toEqual({
      claim_id: "claim-1",
      decision: "REJECT",
      reason: "Receipt is missing",
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("keeps the claim when the reject dialog is dismissed", async () => {
    const user = userEvent.setup();
    handler = (path) =>
      path.endsWith("/expenses/list_claims") ? listOf([claim({ lifecycle: "SUBMITTED" })]) : null;
    mount();
    await user.click(await screen.findByRole("button", { name: "Reject" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Keep claim" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(commandCalls("expenses.claim.decide")).toHaveLength(0);
  });

  it("requires a reason to cancel, then cancels", async () => {
    const user = userEvent.setup();
    handler = (path) => {
      if (path.endsWith("/expenses/list_claims")) return listOf([claim()]);
      if (path.endsWith("/commands/expenses.claim.cancel")) return json(receipt("SUCCEEDED"));
      return null;
    };
    mount();
    await user.click(await screen.findByRole("button", { name: "Cancel" }));
    const dialog = await screen.findByRole("dialog", { name: "Cancel this claim" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel claim" }));
    expect(await within(dialog).findByText("Enter a reason.")).toBeVisible();
    expect(commandCalls("expenses.claim.cancel")).toHaveLength(0);
    await user.type(within(dialog).getByRole("textbox", { name: /Reason/ }), "Entered twice");
    await user.click(within(dialog).getByRole("button", { name: "Cancel claim" }));
    await waitFor(() => expect(commandCalls("expenses.claim.cancel")).toHaveLength(1));
    expect(commandCalls("expenses.claim.cancel")[0]!.body!.payload).toEqual({
      claim_id: "claim-1",
      reason: "Entered twice",
    });
  });

  it("posts an approved claim with the bound document's row version", async () => {
    const user = userEvent.setup();
    handler = (path, _init, url) => {
      if (path.endsWith("/expenses/list_claims"))
        return listOf([claim({ lifecycle: "APPROVED", planned_accounting_date: "2026-11-12" })]);
      if (path.endsWith("/expenses/get_claim"))
        return json({
          ok: true,
          data: { claim_id: "claim-1", employee_header_id: "hdr-emp", card_header_id: "hdr-card" },
        });
      if (path.endsWith("/commercial/get_header")) {
        expect(url.searchParams.get("header_id")).toBe("hdr-emp");
        return json({ ok: true, data: { header_id: "hdr-emp", row_version: 7 } });
      }
      if (path.endsWith("/commands/expenses.claim.post")) return json(receipt("SUCCEEDED"));
      return null;
    };
    mount();
    await user.click(await screen.findByRole("button", { name: "Post" }));
    await waitFor(() => expect(commandCalls("expenses.claim.post")).toHaveLength(1));
    expect(commandCalls("expenses.claim.post")[0]!.body!.payload).toEqual({
      claim_id: "claim-1",
      book_id: BOOK,
      accounting_date: "2026-11-12",
      expected_version: 7,
    });
  });

  it("shows a failed post inline and keeps the Post action", async () => {
    const user = userEvent.setup();
    handler = (path) => {
      if (path.endsWith("/expenses/list_claims")) return listOf([claim({ lifecycle: "APPROVED" })]);
      if (path.endsWith("/expenses/get_claim"))
        return json({ ok: true, data: { claim_id: "claim-1", employee_header_id: "hdr-emp" } });
      if (path.endsWith("/commercial/get_header"))
        return json({ ok: true, data: { row_version: 3 } });
      if (path.endsWith("/commands/expenses.claim.post"))
        return json(receipt("FAILED", { error_reason: "The period is closed." }));
      return null;
    };
    mount();
    await user.click(await screen.findByRole("button", { name: "Post" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The period is closed.");
    expect(screen.getByRole("button", { name: "Post" })).toBeEnabled();
  });
});
