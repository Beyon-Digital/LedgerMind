import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { type Client, Provider as UrqlProvider } from "urql";
import { describe, expect, it, vi } from "vitest";

import JournalEntryForm, { computeTotals } from "./journal-entry-form";
import { OverlayProvider } from "./overlay-provider";
import { AuthSessionProvider } from "../lib/auth/session";
import { TenantContextProvider } from "../lib/auth/tenant-context";

/**
 * Unit tests for the Journal_Entry_Form (Requirements 8.1–8.7).
 *
 * Covers: the exact-decimal balance gate driving submit enablement plus the
 * displayed debit/credit/difference totals (8.2, 8.3); a balanced submit
 * transmitting each amount as its exact `MonetaryString` (8.4); the success
 * confirmation incl. `aggregateVersion` and close (8.5); the `success = false`
 * path showing `errorDetails` and retaining values (8.6); and the `ledger:write`
 * scope gate (8.7). The universal balance-gate coverage lives in the Property 10
 * test (task 9.2); the full booking flow in the INTEGRATION test (task 9.3).
 */

/** URL-safe base64 (no padding), mirroring a JWT segment. */
function base64Url(input: string): string {
  return Buffer.from(input, "utf-8")
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/** A token whose active tenant has (or lacks) `ledger:write`. */
function makeToken(scopes: string[]): string {
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const payload = base64Url(
    JSON.stringify({
      active_tenant_context: "tenant-a",
      tenant_mappings: [{ tenant_id: "tenant-a", label: "Acme", scopes }],
    }),
  );
  return `${header}.${payload}.sig`;
}

/** A fake urql `Client` recording the last mutation variables. */
function makeClient(
  outcome: { data?: unknown; error?: unknown },
): { client: Client; lastVars: () => Record<string, unknown> | undefined } {
  let captured: Record<string, unknown> | undefined;
  const client = {
    mutation: (_doc: unknown, vars: Record<string, unknown>) => {
      captured = vars;
      return { toPromise: async () => outcome };
    },
  } as unknown as Client;
  return { client, lastVars: () => captured };
}

function renderForm(
  client: Client,
  scopes: string[] = ["ledger:write"],
  onClose?: () => void,
): void {
  render(
    <UrqlProvider value={client}>
      <AuthSessionProvider token={makeToken(scopes)}>
        <TenantContextProvider>
          <OverlayProvider>
            <JournalEntryForm onClose={onClose} />
          </OverlayProvider>
        </TenantContextProvider>
      </AuthSessionProvider>
    </UrqlProvider>,
  );
}

const submitButton = () => screen.getByRole("button", { name: /Book entry|Booking/ });

describe("computeTotals", () => {
  it("sums debits and credits and derives the difference via exact decimals", () => {
    const totals = computeTotals([
      { accountNumber: "1000", debitAmount: "100.0000", creditAmount: "" },
      { accountNumber: "2000", debitAmount: "", creditAmount: "60.0000" },
    ]);
    expect(totals.debitTotal).toBe("100");
    expect(totals.creditTotal).toBe("60");
    expect(totals.difference).toBe("40");
    expect(totals.balanced).toBe(false);
    expect(totals.valid).toBe(true);
  });

  it("is balanced when debit total equals credit total exactly", () => {
    const totals = computeTotals([
      { accountNumber: "1000", debitAmount: "0.1", creditAmount: "" },
      { accountNumber: "2000", debitAmount: "0.2", creditAmount: "" },
      { accountNumber: "3000", debitAmount: "", creditAmount: "0.3" },
    ]);
    // 0.1 + 0.2 === 0.3 exactly under the Decimal_Engine (not binary float).
    expect(totals.balanced).toBe(true);
  });

  it("flags an invalid amount without approximating it", () => {
    const totals = computeTotals([
      { accountNumber: "1000", debitAmount: "abc", creditAmount: "" },
    ]);
    expect(totals.valid).toBe(false);
  });
});

describe("JournalEntryForm", () => {
  it("keeps submit disabled while unbalanced and enables it when balanced", () => {
    const { client } = makeClient({ data: {} });
    renderForm(client);

    // Single empty line: 0 === 0 is balanced, so submit is enabled initially.
    expect(submitButton()).toBeEnabled();

    fireEvent.change(screen.getByLabelText("Debit"), {
      target: { value: "100.0000" },
    });
    // Now debits (100) ≠ credits (0): disabled, and the difference is shown.
    expect(submitButton()).toBeDisabled();
    expect(document.querySelector("[data-debit-total]")).toHaveTextContent(
      "100.0000",
    );
    expect(document.querySelector("[data-difference]")).toHaveTextContent(
      "100.0000",
    );

    fireEvent.change(screen.getByLabelText("Credit"), {
      target: { value: "100.0000" },
    });
    expect(submitButton()).toBeEnabled();
  });

  it("submits exact MonetaryString amounts, shows aggregateVersion, and closes", async () => {
    const { client, lastVars } = makeClient({
      data: {
        bookManualJournalEntry: {
          success: true,
          aggregateVersion: 7,
          errorDetails: null,
        },
      },
    });
    const onClose = vi.fn();
    renderForm(client, ["ledger:write"], onClose);

    fireEvent.change(screen.getByLabelText("Account #"), {
      target: { value: "1000" },
    });
    fireEvent.change(screen.getByLabelText("Debit"), {
      target: { value: "1200.5000" },
    });
    fireEvent.change(screen.getByLabelText("Credit"), {
      target: { value: "1200.5000" },
    });

    fireEvent.click(submitButton());

    await waitFor(() => expect(onClose).toHaveBeenCalled());

    const input = lastVars()?.input as {
      lines: Array<Record<string, unknown>>;
    };
    const firstLine = input.lines[0] ?? {};
    expect(firstLine.debitAmount).toBe("1200.5000");
    expect(firstLine.creditAmount).toBe("1200.5000");
    // Transmitted as strings, never floats.
    expect(typeof firstLine.debitAmount).toBe("string");
    expect(
      screen.getByText(/Aggregate version 7/),
    ).toBeInTheDocument();
  });

  it("shows errorDetails and retains entered values when success = false", async () => {
    const { client } = makeClient({
      data: {
        bookManualJournalEntry: {
          success: false,
          aggregateVersion: 0,
          errorDetails: "Account 9999 does not exist",
        },
      },
    });
    renderForm(client);

    fireEvent.change(screen.getByLabelText("Debit"), {
      target: { value: "50.0000" },
    });
    fireEvent.change(screen.getByLabelText("Credit"), {
      target: { value: "50.0000" },
    });
    fireEvent.click(submitButton());

    await waitFor(() =>
      expect(screen.getByText("Account 9999 does not exist")).toBeInTheDocument(),
    );
    // Values retained.
    expect(screen.getByLabelText("Debit")).toHaveValue("50.0000");
    expect(screen.getByLabelText("Credit")).toHaveValue("50.0000");
  });

  it("disables the booking action when the active context lacks ledger:write", () => {
    const { client } = makeClient({ data: {} });
    renderForm(client, ["ledger:read"]);

    expect(submitButton()).toBeDisabled();
    const gate = document.querySelector(
      '[data-scope-gated][data-required-scope="ledger:write"]',
    );
    expect(gate).toHaveAttribute("data-allowed", "false");
  });
});
