import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { AddPayeeDialog, accountNumberError, routingCodeError } from "./AddPayeeDialog";

const NUMBER = "1234567890";
const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const receipt = (state: string, extra: Record<string, unknown> = {}) =>
  json({ receipt: { state, ...extra }, effects: [] });

interface Sent {
  op: string;
  body: { idempotency_key: string; payload: Record<string, unknown> };
  raw: string;
}
let sent: Sent[];
let storeReply: () => Response;
let registerReply: () => Response;
/** The capability report; a function that throws simulates a failed fetch. */
let capabilitiesReply: () => Response;
const caps = (reason: string | null) =>
  json({
    ok: true,
    data: {
      operations: [
        {
          operation: "commercial.bank_detail.store",
          available: reason === null,
          unavailable_reason: reason,
        },
      ],
    },
  });

beforeEach(() => {
  sent = [];
  storeReply = () =>
    receipt("SUCCEEDED", { result: { secret_ref: "bds_abc", account_display: "****7890" } });
  registerReply = () =>
    receipt("SUCCEEDED", { result: { beneficiary_id: "ben-1", status: "ACTIVE", revision: 1 } });
  capabilitiesReply = () => caps(null);
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const path = new URL(String(input)).pathname;
      if (path.endsWith("/capabilities")) return capabilitiesReply();
      const op = path.split("/commands/")[1] ?? path;
      const raw = String(init.body ?? "");
      sent.push({ op, body: JSON.parse(raw || "{}"), raw });
      if (op === "commercial.bank_detail.store") return storeReply();
      if (op === "commercial.beneficiary.register") return registerReply();
      throw new Error(`Unexpected call: ${path}`);
    }) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount(overrides: Partial<React.ComponentProps<typeof AddPayeeDialog>> = {}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const onAdded = vi.fn();
  const onOpenChange = vi.fn();
  const props = {
    open: true,
    onOpenChange,
    partyId: "party-1",
    defaultCurrency: "USD",
    onAdded,
    ...overrides,
  };
  const view = render(
    <QueryClientProvider client={client}>
      <AddPayeeDialog {...props} />
    </QueryClientProvider>,
  );
  const rerender = (next: Partial<typeof props>) =>
    view.rerender(
      <QueryClientProvider client={client}>
        <AddPayeeDialog {...props} {...next} />
      </QueryClientProvider>,
    );
  return { client, onAdded, onOpenChange, rerender };
}

const ops = (name: string) => sent.filter((s) => s.op === name);

describe("account number and routing code validation", () => {
  it("accepts 5 to 20 digits and IBAN-shaped values, ignoring spaces and hyphens", () => {
    expect(accountNumberError("1234-5678 90")).toBeNull();
    expect(accountNumberError("12345")).toBeNull();
    expect(accountNumberError("GB82 WEST 1234 5698 7654 32")).toBeNull();
    expect(accountNumberError("")).toBe("Enter the account number.");
    expect(accountNumberError("1234")).toBe("Enter 5 to 20 digits.");
    expect(accountNumberError("1".repeat(21))).toBe("Enter 5 to 20 digits.");
    expect(accountNumberError("12/34567")).toBe("Use letters and digits only.");
    expect(accountNumberError("ABCDEFGHIJKLMNOP")).toMatch(/IBAN/);
    expect(accountNumberError("GB82WEST1")).toMatch(/IBAN/);
    expect(routingCodeError("")).toBeNull();
    expect(routingCodeError("HDFC 0001234")).toBeNull();
    expect(routingCodeError("A".repeat(17))).toBe("Use up to 16 letters or digits.");
    expect(routingCodeError("HDFC/0001")).toBe("Use up to 16 letters or digits.");
  });
});

describe("AddPayeeDialog vault readiness", () => {
  it("says before submit that the key is missing and disables Save", async () => {
    capabilitiesReply = () => caps("vault_not_configured");
    mount();
    expect(await screen.findByRole("alert")).toHaveTextContent(/no encryption key/);
    expect(screen.getByRole("button", { name: "Save payee" })).toBeDisabled();
    expect(sent).toHaveLength(0);
  });

  it("uses its own words when the key is invalid", async () => {
    capabilitiesReply = () => caps("vault_key_invalid");
    mount();
    expect(await screen.findByRole("alert")).toHaveTextContent(/key is not valid/);
    expect(screen.getByRole("button", { name: "Save payee" })).toBeDisabled();
  });

  it("leaves Save enabled and silent when the vault is ready", async () => {
    mount();
    await waitFor(() => expect(screen.getByRole("button", { name: "Save payee" })).toBeEnabled());
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("never blocks the dialog when the capability report cannot be read", async () => {
    capabilitiesReply = () => {
      throw new Error("offline");
    };
    mount();
    await new Promise((r) => setTimeout(r, 30));
    expect(screen.getByRole("button", { name: "Save payee" })).toBeEnabled();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});

describe("AddPayeeDialog", () => {
  it("defaults the label and the bill's currency, and offers Save payee", () => {
    mount();
    expect(screen.getByLabelText(/Label/)).toHaveValue("Main account");
    expect(screen.getByRole("combobox", { name: "Currency" })).toHaveTextContent("USD");
    expect(screen.getByRole("button", { name: "Save payee" })).toBeVisible();
  });

  it("explains each invalid field and sends nothing", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    expect(await screen.findByText("Enter the account number.")).toBeVisible();

    await user.type(screen.getByLabelText(/Account number/), "123");
    expect(screen.getByText("Enter 5 to 20 digits.")).toBeVisible();

    await user.type(screen.getByLabelText(/Routing code/), "ABCDEFGHIJKLMNOPQ");
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    expect(screen.getByText("Use up to 16 letters or digits.")).toBeVisible();

    await user.clear(screen.getByLabelText(/Label/));
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    expect(screen.getByText("Enter a name for this account.")).toBeVisible();
    expect(sent).toHaveLength(0);
  });

  it("sends the number only to the store command, then records the masked payee", async () => {
    const user = userEvent.setup();
    const { onAdded, onOpenChange } = mount();
    await user.type(screen.getByLabelText(/Account number/), "1234 5678-90");
    await user.type(screen.getByLabelText(/Routing code/), "hdfc 0001234");
    await user.type(screen.getByLabelText(/Account holder/), "Paper Supply Ltd");
    await user.click(screen.getByRole("button", { name: "Save payee" }));

    await waitFor(() => expect(onAdded).toHaveBeenCalledTimes(1));
    expect(sent.map((s) => s.op)).toEqual([
      "commercial.bank_detail.store",
      "commercial.beneficiary.register",
    ]);
    const [store, register] = sent as [Sent, Sent];
    expect(store.body.payload).toEqual({
      account_number: NUMBER,
      routing_code: "hdfc0001234",
      account_holder: "Paper Supply Ltd",
    });
    // The attempt key is random, never derived from the number.
    expect(store.body.idempotency_key).toMatch(/^bank-detail-/);
    expect(store.body.idempotency_key).not.toContain(NUMBER);
    // The register command carries only the reference and the masked display.
    expect(register.raw).not.toContain(NUMBER);
    expect(register.body.payload).toEqual({
      party_id: "party-1",
      label: "Main account",
      currency: "USD",
      account_display: "****7890",
      secret_ref: "bds_abc",
    });
    expect(onAdded).toHaveBeenCalledWith(
      expect.objectContaining({
        beneficiary_id: "ben-1",
        label: "Main account",
        currency: "USD",
        account_display: "****7890",
      }),
    );
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("records the mask exactly as storing returned it, never one of its own making", async () => {
    // Too short to show any digit, and written as only the server would.
    storeReply = () =>
      receipt("SUCCEEDED", { result: { secret_ref: "bds_s", account_display: " **** " } });
    const user = userEvent.setup();
    const { onAdded } = mount();
    await user.type(screen.getByLabelText(/Account number/), "123456");
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    await waitFor(() => expect(onAdded).toHaveBeenCalledTimes(1));
    expect(ops("commercial.beneficiary.register")[0]!.body.payload).toMatchObject({
      account_display: " **** ",
      secret_ref: "bds_s",
    });
  });

  it("asks for the number again when the server says the stored account is another", async () => {
    registerReply = () =>
      receipt("DENIED", { error_code: "FORBIDDEN", error_reason: "payee_account_mismatch" });
    const user = userEvent.setup();
    mount();
    await user.type(screen.getByLabelText(/Account number/), NUMBER);
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The stored account doesn’t match this payee. Enter the account number again.",
    );
    expect(screen.getByLabelText(/Account number/)).toHaveValue("");
  });

  it("keeps the dialog open with an inline error when the store is denied, and registers nothing", async () => {
    storeReply = () =>
      receipt("DENIED", {
        error_code: "PERMISSION_DENIED",
        error_reason: "You can't add bank details.",
      });
    const user = userEvent.setup();
    const { onAdded, onOpenChange } = mount();
    await user.type(screen.getByLabelText(/Account number/), NUMBER);
    await user.click(screen.getByRole("button", { name: "Save payee" }));

    expect(await screen.findByText("You can't add bank details.")).toBeVisible();
    expect(ops("commercial.beneficiary.register")).toHaveLength(0);
    expect(onAdded).not.toHaveBeenCalled();
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
    // The number is still there to correct and retry.
    expect(screen.getByLabelText(/Account number/)).toHaveValue(NUMBER);
    expect(screen.getByRole("button", { name: "Save payee" })).toBeEnabled();
  });

  it("shows an inline error for an HTTP failure without registering", async () => {
    storeReply = () => json({ error: { code: "BAD_REQUEST", reason: "Bad details" } }, 400);
    const user = userEvent.setup();
    mount();
    await user.type(screen.getByLabelText(/Account number/), NUMBER);
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Bad details/);
    expect(ops("commercial.beneficiary.register")).toHaveLength(0);
  });

  it("tells the owner when this server has no encryption key and keeps the dialog open", async () => {
    storeReply = () =>
      receipt("FAILED", { error_code: "FEATURE_UNAVAILABLE", error_reason: "bank_detail_vault" });
    const user = userEvent.setup();
    const { onOpenChange } = mount();
    await user.type(screen.getByLabelText(/Account number/), NUMBER);
    await user.click(screen.getByRole("button", { name: "Save payee" }));

    expect(
      await screen.findByText(
        "Bank details can't be stored yet because this server has no encryption key. Ask your administrator to set FINANCE_SECRETS_KEY.",
      ),
    ).toBeVisible();
    expect(ops("commercial.beneficiary.register")).toHaveLength(0);
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
    expect(screen.getByRole("button", { name: "Save payee" })).toBeVisible();
  });

  it("reuses the attempt key on a retry of the same details and mints a new one after an edit", async () => {
    storeReply = () =>
      receipt("FAILED", { error_code: "DEPENDENCY", error_reason: "Try again later." });
    const user = userEvent.setup();
    mount();
    await user.type(screen.getByLabelText(/Account number/), NUMBER);
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    await screen.findByText("Try again later.");
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    await waitFor(() => expect(ops("commercial.bank_detail.store")).toHaveLength(2));
    const [first, second] = ops("commercial.bank_detail.store");
    expect(second!.body.idempotency_key).toBe(first!.body.idempotency_key);

    await user.type(screen.getByLabelText(/Account number/), "1");
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    await waitFor(() => expect(ops("commercial.bank_detail.store")).toHaveLength(3));
    expect(ops("commercial.bank_detail.store")[2]!.body.idempotency_key).not.toBe(
      first!.body.idempotency_key,
    );
  });

  it("after a store succeeds but the register fails, drops the number, shows the mask and retries only the register", async () => {
    registerReply = () =>
      receipt("DENIED", { error_code: "PERMISSION_DENIED", error_reason: "Not allowed." });
    const user = userEvent.setup();
    const { onAdded } = mount();
    await user.type(screen.getByLabelText(/Account number/), NUMBER);
    await user.click(screen.getByRole("button", { name: "Save payee" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(
      /stored, but the payee was not recorded/,
    );
    expect(screen.queryByLabelText(/Account number/)).not.toBeInTheDocument();
    expect(screen.getByText("****7890")).toBeVisible();
    expect(document.body.innerHTML).not.toContain(NUMBER);

    registerReply = () =>
      receipt("SUCCEEDED", { result: { beneficiary_id: "ben-2", status: "ACTIVE", revision: 1 } });
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    await waitFor(() => expect(onAdded).toHaveBeenCalledTimes(1));
    expect(ops("commercial.bank_detail.store")).toHaveLength(1);
    expect(ops("commercial.beneficiary.register")).toHaveLength(2);
  });

  it("starts every open as a fresh attempt: blank number and a new attempt key", async () => {
    storeReply = () =>
      receipt("FAILED", { error_code: "DEPENDENCY", error_reason: "Try again later." });
    const user = userEvent.setup();
    const { rerender } = mount();
    await user.type(screen.getByLabelText(/Account number/), NUMBER);
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    await screen.findByText("Try again later.");

    rerender({ open: false });
    expect(screen.queryByLabelText(/Account number/)).not.toBeInTheDocument();
    rerender({ open: true });
    expect(screen.getByLabelText(/Account number/)).toHaveValue("");
    expect(screen.queryByText("Try again later.")).not.toBeInTheDocument();

    await user.type(screen.getByLabelText(/Account number/), NUMBER);
    await user.click(screen.getByRole("button", { name: "Save payee" }));
    await waitFor(() => expect(ops("commercial.bank_detail.store")).toHaveLength(2));
    const [first, second] = ops("commercial.bank_detail.store");
    expect(second!.body.idempotency_key).not.toBe(first!.body.idempotency_key);
  });
});
