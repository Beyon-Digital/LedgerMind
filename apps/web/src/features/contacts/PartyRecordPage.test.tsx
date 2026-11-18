import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import type { PartyRecord } from "../suite/api";
import { PartyRecordPage } from "./PartyRecordPage";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const read = (data: unknown) => json({ ok: true, data });

const PARTY: PartyRecord = {
  party_id: "party-1",
  display_name: "Acme Traders",
  party_kind: "ORGANIZATION",
  status: "ACTIVE",
  external_ref: null,
  notes: "Prefers email",
  row_version: 4,
  roles: ["CUSTOMER"],
  default_payment_terms_id: "terms-30",
  credit_limit: "125000.5000",
  default_currency: "INR",
  tax_treatment: "REGISTERED",
  warnings: [],
  default_payment_terms: {
    payment_terms_id: "terms-30",
    code: "NET30",
    label: "Net 30",
    due_days: 30,
  },
  addresses: [
    {
      address_id: "addr-1",
      address_kind: "BILLING",
      line1: "1 Market Road",
      line2: null,
      city: "Pune",
      region: "Maharashtra",
      postal_code: "411001",
      country_code: "IN",
      is_primary: true,
    },
    {
      address_id: "addr-2",
      address_kind: "SHIPPING",
      line1: "9 Dock Lane",
      line2: null,
      city: "Surat",
      region: "Gujarat",
      postal_code: "395001",
      country_code: "IN",
      is_primary: false,
    },
  ],
  channels: [
    {
      channel_id: "ch-1",
      channel: "EMAIL",
      channel_value: "ap@acme.test",
      is_primary: true,
      verified: false,
    },
  ],
  tax_identities: [
    {
      tax_identity_id: "tax-1",
      jurisdiction: "IN",
      identity_type: "GSTIN",
      identity_value: "27AAPFU0939F1ZV",
      valid_from: null,
      valid_to: null,
    },
  ],
};

interface Sent {
  op: string;
  payload: Record<string, unknown>;
  key: string;
}
let sent: Sent[];
let party: PartyRecord;
let reply: (op: string) => Response;

beforeEach(() => {
  sent = [];
  party = PARTY;
  reply = () => json({ receipt: { state: "SUCCEEDED", result: { row_version: 5 } }, effects: [] });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      if (url.pathname.includes("/commands/")) {
        const op = url.pathname.split("/commands/")[1] ?? "";
        const body = JSON.parse(String(init.body ?? "{}")) as {
          idempotency_key: string;
          payload: Record<string, unknown>;
        };
        sent.push({ op, payload: body.payload, key: body.idempotency_key });
        return reply(op);
      }
      if (url.pathname.endsWith("/get_party")) return read(party);
      if (url.pathname.endsWith("/list_payment_terms"))
        return read({
          items: [
            { payment_terms_id: "terms-30", code: "NET30", label: "Net 30", due_days: 30 },
            { payment_terms_id: "terms-7", code: "NET7", label: "Net 7", due_days: 7 },
          ],
        });
      if (url.pathname.endsWith("/list_beneficiaries")) return read({ items: [] });
      if (url.pathname.endsWith("/preferences"))
        return json({
          base_currency: "INR",
          country: "IN",
          fiscal_year_start_month: 4,
          business_type: "service",
          version: 1,
          updated_at: "",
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

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <PartyRecordPage partyId="party-1" kind="CUSTOMER" />
    </QueryClientProvider>,
  );
}

describe("PartyRecordPage", () => {
  it("shows the whole record: terms, contacts, addresses by kind and tax numbers", async () => {
    mount();
    expect(await screen.findByRole("heading", { name: "Acme Traders" })).toBeTruthy();
    expect(screen.getByText("Net 30 (30 days)")).toBeTruthy();
    expect(screen.getByText("ap@acme.test")).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Billing" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Shipping" })).toBeTruthy();
    expect(screen.getByText("9 Dock Lane")).toBeTruthy();
    expect(screen.getByText("27AAPFU0939F1ZV")).toBeTruthy();
    // A customer has no bank section.
    expect(screen.queryByRole("heading", { name: "Bank details" })).toBeNull();
  });

  it("edits an address in place: the update names the address id and the party version", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(
      await screen.findByRole("button", { name: /Edit billing address 1 Market Road/ }),
    );
    const dialog = await screen.findByRole("dialog");
    const street = within(dialog).getByLabelText(/Street address/);
    await user.clear(street);
    await user.type(street, "2 Annex Road");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("commercial.party.update");
    expect(sent[0]?.payload.party_id).toBe("party-1");
    expect(sent[0]?.payload.expected_version).toBe(4);
    const [change] = sent[0]?.payload.addresses as Array<Record<string, unknown>>;
    expect(change?.address_id).toBe("addr-1");
    expect(change?.line1).toBe("2 Annex Road");
    expect(change?.address_kind).toBe("BILLING");
  });

  it("adds a new address with a key and no id, and refuses an empty street", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Add address" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Add address" }));
    expect(await within(dialog).findByText("Enter the street address.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    await user.type(within(dialog).getByLabelText(/Street address/), "3 Harbour Road");
    await user.click(within(dialog).getByRole("button", { name: "Add address" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    const [change] = sent[0]?.payload.addresses as Array<Record<string, unknown>>;
    expect(change).not.toHaveProperty("address_id");
    expect(typeof change?.address_key).toBe("string");
    expect(change?.country_code).toBe("IN");
  });

  it("changes roles and creates payment terms from the details dialog", async () => {
    const user = userEvent.setup();
    reply = (op) =>
      op === "commercial.terms.upsert"
        ? json({
            receipt: { state: "SUCCEEDED", result: { payment_terms_id: "terms-new" } },
            effects: [],
          })
        : json({ receipt: { state: "SUCCEEDED", result: { row_version: 5 } }, effects: [] });
    mount();
    await user.click(
      (await screen.findAllByRole("button", { name: "Edit details" }))[0] as HTMLElement,
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("checkbox", { name: "Payee" }));
    await user.click(within(dialog).getByRole("button", { name: "New payment terms" }));
    await user.type(within(dialog).getByLabelText(/^Code/), "NET45");
    await user.type(within(dialog).getByLabelText(/^Label/), "Net 45");
    const days = within(dialog).getByLabelText(/Days until due/);
    await user.clear(days);
    await user.type(days, "45");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[0]?.op).toBe("commercial.terms.upsert");
    expect(sent[0]?.payload).toMatchObject({ code: "NET45", label: "Net 45", due_days: 45 });
    expect(sent[1]?.op).toBe("commercial.party.update");
    expect(sent[1]?.payload.open_roles).toEqual(["PAYEE"]);
    expect(sent[1]?.payload.default_payment_terms_id).toBe("terms-new");
  });

  it("shows the server's refusal in the dialog and keeps it open", async () => {
    const user = userEvent.setup();
    reply = () =>
      json({ receipt: { state: "FAILED", error_reason: "version_conflict:parties" }, effects: [] });
    mount();
    await user.click(await screen.findByRole("button", { name: "Add email" }));
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByLabelText(/Email address/), "new@acme.test");
    await user.click(within(dialog).getByRole("button", { name: "Add" }));
    expect(await within(dialog).findByRole("alert")).toBeTruthy();
    expect(screen.getByRole("dialog")).toBeTruthy();
  });

  it("shows a bank section for a vendor", async () => {
    party = { ...PARTY, roles: ["VENDOR"] };
    mount();
    expect(await screen.findByRole("heading", { name: "Bank details" })).toBeTruthy();
    expect(await screen.findByText(/No bank details yet/)).toBeTruthy();
  });

  it("shows tax treatment, credit limit, the state a GSTIN carries and the things to check", async () => {
    party = {
      ...PARTY,
      warnings: [
        {
          code: "state_mismatch",
          message: "The GSTIN is registered in Maharashtra but this address is in Karnataka.",
          address_id: "addr-1",
        },
      ],
      tax_identities: [
        {
          ...PARTY.tax_identities[0]!,
          state_code: "27",
          state_name: "Maharashtra",
          checksum_valid: true,
        },
      ],
    };
    mount();
    expect(await screen.findByText("Registered")).toBeTruthy();
    expect(screen.getByText("INR 1,25,000.50")).toBeTruthy();
    expect(screen.getByText(/Registered in Maharashtra/)).toBeTruthy();
    const list = screen.getByRole("list", { name: "Things to check" });
    expect(
      within(list).getByText(/registered in Maharashtra but this address is in Karnataka/),
    ).toBeTruthy();
  });

  it("sends the commercial fields and blocks a credit limit with too many decimals", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(
      (await screen.findAllByRole("button", { name: "Edit details" }))[0] as HTMLElement,
    );
    const dialog = await screen.findByRole("dialog");
    const limit = within(dialog).getByLabelText(/Credit limit/);
    await user.clear(limit);
    await user.type(limit, "1.00001");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/at most four decimals/)).toBeTruthy();
    expect(sent).toHaveLength(0);
    await user.clear(limit);
    await user.type(limit, "300000.25");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload.credit_limit).toBe("300000.25");
    expect(sent[0]?.payload).not.toHaveProperty("tax_treatment");
  });

  it("explains in a sentence why a tax number was refused", async () => {
    const user = userEvent.setup();
    reply = () =>
      json({
        receipt: { state: "DENIED", error_reason: "invalid_tax_identity:gstin_invalid" },
        effects: [],
      });
    mount();
    await user.click(await screen.findByRole("button", { name: "Add tax number" }));
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByLabelText(/Number/), "27AAPFU0939F1ZA");
    await user.click(within(dialog).getByRole("button", { name: "Add" }));
    expect(await within(dialog).findByText(/not a valid GSTIN/)).toBeTruthy();
  });
});
