import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { type Client, Provider as UrqlProvider } from "urql";
import { describe, expect, it, vi } from "vitest";

import JournalEntryForm from "./journal-entry-form";
import { OverlayProvider } from "./overlay-provider";
import { AuthSessionProvider } from "../lib/auth/session";
import { TenantContextProvider } from "../lib/auth/tenant-context";
import { BOOK_MANUAL_JOURNAL_ENTRY } from "../lib/graphql/operations";
import type { JournalEntryInput } from "../lib/graphql/types";

/**
 * INTEGRATION test for the Journal_Entry_Form booking flow (Requirements 8.4,
 * 8.5, 8.6).
 *
 * Unlike the co-located unit tests, this exercises the *real* wiring end to
 * end: the {@link JournalEntryForm} composes a {@link JournalEntryInput}, hands
 * it to the real `bookManualJournalEntry` typed operation (which selects the
 * real `BOOK_MANUAL_JOURNAL_ENTRY` document and decodes the `TransactionStatus`
 * via the money-safe codec), and only the urql `Client` transport at the very
 * edge is mocked. The mock records the exact GraphQL document and variables it
 * is asked to transmit, and returns a realistic nested GraphQL response.
 *
 * We assert:
 * - a balanced submit invokes `bookManualJournalEntry` against the mocked
 *   client, transmitting each `debitAmount`/`creditAmount` as its exact
 *   `MonetaryString` (verbatim string, never a float) (8.4);
 * - a `success = true` response shows the returned `aggregateVersion` and
 *   closes the form (8.5);
 * - a `success = false` response shows the returned `errorDetails` and retains
 *   the user's entered values (8.6).
 */

/** URL-safe base64 (no padding), mirroring a JWT segment. */
function base64Url(input: string): string {
  return Buffer.from(input, "utf-8")
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/** A token whose active tenant carries the given scopes. */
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

/** The shape captured off the transport when a mutation is transmitted. */
interface CapturedMutation {
  document: unknown;
  variables: Record<string, unknown> | undefined;
}

/**
 * A fake urql `Client` recording every mutation (document + variables) and
 * replying with a realistic nested GraphQL response envelope, exactly as the
 * real `bookManualJournalEntry` operation expects to decode.
 */
function makeClient(response: {
  success: boolean;
  aggregateVersion: number;
  errorDetails: string | null;
}): { client: Client; calls: CapturedMutation[] } {
  const calls: CapturedMutation[] = [];
  const client = {
    mutation: (document: unknown, variables: Record<string, unknown>) => {
      calls.push({ document, variables });
      return {
        toPromise: async () => ({
          data: { bookManualJournalEntry: { ...response } },
        }),
      };
    },
  } as unknown as Client;
  return { client, calls };
}

function renderForm(client: Client, onClose?: () => void): void {
  render(
    <UrqlProvider value={client}>
      <AuthSessionProvider token={makeToken(["ledger:write"])}>
        <TenantContextProvider>
          <OverlayProvider>
            <JournalEntryForm onClose={onClose} />
          </OverlayProvider>
        </TenantContextProvider>
      </AuthSessionProvider>
    </UrqlProvider>,
  );
}

const submitButton = () =>
  screen.getByRole("button", { name: /Book entry|Booking/ });

describe("JournalEntryForm booking flow (integration)", () => {
  it("submits bookManualJournalEntry with exact string amounts, shows aggregateVersion, and closes on success", async () => {
    const { client, calls } = makeClient({
      success: true,
      aggregateVersion: 42,
      errorDetails: null,
    });
    const onClose = vi.fn();
    renderForm(client, onClose);

    // A balanced two-line entry with fractional amounts. Debit line one +
    // debit line two === the single credit, all exact under the Decimal_Engine.
    fireEvent.change(screen.getByLabelText("Account #"), {
      target: { value: "1000" },
    });
    fireEvent.change(screen.getByLabelText("Debit"), {
      target: { value: "100.2500" },
    });

    fireEvent.click(screen.getByRole("button", { name: "Add line" }));

    const accounts = screen.getAllByLabelText("Account #");
    const debits = screen.getAllByLabelText("Debit");
    const credits = screen.getAllByLabelText("Credit");
    fireEvent.change(accounts[1]!, { target: { value: "2000" } });
    fireEvent.change(debits[1]!, { target: { value: "50.7500" } });
    // Single credit balancing both debits: 100.2500 + 50.7500 === 151.0000.
    fireEvent.change(credits[0]!, { target: { value: "151.0000" } });

    // Balanced → enabled.
    expect(submitButton()).toBeEnabled();

    fireEvent.click(submitButton());

    // The success path closes the form (8.5).
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));

    // Exactly one mutation was transmitted, using the real operation document.
    expect(calls).toHaveLength(1);
    expect(calls[0]!.document).toBe(BOOK_MANUAL_JOURNAL_ENTRY);

    // Each amount crossed the transport as its exact MonetaryString — verbatim
    // strings, never coerced through a float (8.4).
    const input = calls[0]!.variables?.input as JournalEntryInput;
    expect(input.lines).toHaveLength(2);
    expect(input.lines[0]!.debitAmount).toBe("100.2500");
    expect(input.lines[0]!.creditAmount).toBe("151.0000");
    expect(input.lines[1]!.debitAmount).toBe("50.7500");
    expect(input.lines[1]!.creditAmount).toBe("0");
    for (const line of input.lines) {
      expect(typeof line.debitAmount).toBe("string");
      expect(typeof line.creditAmount).toBe("string");
    }

    // Confirmation includes the returned aggregateVersion (8.5).
    expect(screen.getByText(/Aggregate version 42/)).toBeInTheDocument();
  });

  it("shows errorDetails and retains entered values when success = false", async () => {
    const { client, calls } = makeClient({
      success: false,
      aggregateVersion: 0,
      errorDetails: "Account 9999 is not open for posting",
    });
    const onClose = vi.fn();
    renderForm(client, onClose);

    fireEvent.change(screen.getByLabelText("Description"), {
      target: { value: "Correcting entry" },
    });
    fireEvent.change(screen.getByLabelText("Account #"), {
      target: { value: "9999" },
    });
    fireEvent.change(screen.getByLabelText("Debit"), {
      target: { value: "75.5000" },
    });
    fireEvent.change(screen.getByLabelText("Credit"), {
      target: { value: "75.5000" },
    });

    fireEvent.click(submitButton());

    // The failure details are surfaced (8.6).
    await waitFor(() =>
      expect(
        screen.getByText("Account 9999 is not open for posting"),
      ).toBeInTheDocument(),
    );

    // The mutation was transmitted once, but the form did NOT close (8.6).
    expect(calls).toHaveLength(1);
    expect(onClose).not.toHaveBeenCalled();

    // The user's entered values are retained verbatim (8.6).
    expect(screen.getByLabelText("Description")).toHaveValue("Correcting entry");
    expect(screen.getByLabelText("Account #")).toHaveValue("9999");
    expect(screen.getByLabelText("Debit")).toHaveValue("75.5000");
    expect(screen.getByLabelText("Credit")).toHaveValue("75.5000");
  });
});
