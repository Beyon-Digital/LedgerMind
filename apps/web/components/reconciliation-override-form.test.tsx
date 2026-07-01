import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { type Client, Provider as UrqlProvider } from "urql";
import { describe, expect, it } from "vitest";

import ReconciliationOverrideForm, {
  canSubmitOverride,
} from "./reconciliation-override-form";
import { OverlayProvider } from "./overlay-provider";
import { AuthSessionProvider } from "../lib/auth/session";
import { TenantContextProvider } from "../lib/auth/tenant-context";

/**
 * Unit tests for the Reconciliation_Override_Form (Requirements 9.1–9.6).
 *
 * Covers: the three presented fields (9.1); the reason-non-empty submit gate
 * (9.2); a valid submit invoking `overrideAiReconciliation` with the supplied
 * fields (9.3); the success confirmation incl. `reconciledAt` (9.4); the
 * `success = false` override-failed message with retained values (9.5); and the
 * `invoice:approve` scope gate (9.6). The universal submit-gate coverage lives
 * in the Property 11 test (task 10.2).
 */

/** URL-safe base64 (no padding), mirroring a JWT segment. */
function base64Url(input: string): string {
  return Buffer.from(input, "utf-8")
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/** A token whose active tenant has (or lacks) `invoice:approve`. */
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
function makeClient(outcome: { data?: unknown; error?: unknown }): {
  client: Client;
  lastVars: () => Record<string, unknown> | undefined;
} {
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
  scopes: string[] = ["invoice:approve"],
  onClose?: () => void,
): void {
  render(
    <UrqlProvider value={client}>
      <AuthSessionProvider token={makeToken(scopes)}>
        <TenantContextProvider>
          <OverlayProvider>
            <ReconciliationOverrideForm onClose={onClose} />
          </OverlayProvider>
        </TenantContextProvider>
      </AuthSessionProvider>
    </UrqlProvider>,
  );
}

const submitButton = () =>
  screen.getByRole("button", { name: /Override reconciliation|Overriding/ });

describe("canSubmitOverride", () => {
  it("is false for an empty or whitespace-only reason", () => {
    expect(canSubmitOverride("")).toBe(false);
    expect(canSubmitOverride("   ")).toBe(false);
  });

  it("is true for a non-empty reason", () => {
    expect(canSubmitOverride("wrong match")).toBe(true);
  });
});

describe("ReconciliationOverrideForm", () => {
  it("presents fields for bankTransactionId, matchedSystemEntityId, and overrideReason", () => {
    const { client } = makeClient({ data: {} });
    renderForm(client);

    expect(screen.getByLabelText("Bank transaction ID")).toBeInTheDocument();
    expect(
      screen.getByLabelText("Matched system entity ID"),
    ).toBeInTheDocument();
    expect(screen.getByLabelText("Override reason")).toBeInTheDocument();
  });

  it("keeps submit disabled while the override reason is empty and enables it once provided", () => {
    const { client } = makeClient({ data: {} });
    renderForm(client);

    expect(submitButton()).toBeDisabled();

    fireEvent.change(screen.getByLabelText("Override reason"), {
      target: { value: "Bank txn belongs to invoice 42" },
    });
    expect(submitButton()).toBeEnabled();
  });

  it("invokes overrideAiReconciliation with the supplied fields and shows reconciledAt on success", async () => {
    const { client, lastVars } = makeClient({
      data: {
        overrideAiReconciliation: {
          success: true,
          reconciledAt: "2026-01-15T10:30:00Z",
        },
      },
    });
    renderForm(client);

    fireEvent.change(screen.getByLabelText("Bank transaction ID"), {
      target: { value: "bank-txn-1" },
    });
    fireEvent.change(screen.getByLabelText("Matched system entity ID"), {
      target: { value: "entity-9" },
    });
    fireEvent.change(screen.getByLabelText("Override reason"), {
      target: { value: "Mismatched vendor" },
    });
    fireEvent.click(submitButton());

    await waitFor(() =>
      expect(
        screen.getByText(/Reconciled at 2026-01-15T10:30:00Z/),
      ).toBeInTheDocument(),
    );

    const vars = lastVars();
    expect(vars?.bankTransactionId).toBe("bank-txn-1");
    expect(vars?.matchedSystemEntityId).toBe("entity-9");
    expect(vars?.overrideReason).toBe("Mismatched vendor");
  });

  it("shows an override-failed message and retains entered values when success = false", async () => {
    const { client } = makeClient({
      data: {
        overrideAiReconciliation: {
          success: false,
          reconciledAt: "",
        },
      },
    });
    renderForm(client);

    fireEvent.change(screen.getByLabelText("Bank transaction ID"), {
      target: { value: "bank-txn-1" },
    });
    fireEvent.change(screen.getByLabelText("Override reason"), {
      target: { value: "Mismatched vendor" },
    });
    fireEvent.click(submitButton());

    await waitFor(() =>
      expect(screen.getByRole("alert")).toBeInTheDocument(),
    );
    // Values retained (Req 9.5).
    expect(screen.getByLabelText("Bank transaction ID")).toHaveValue(
      "bank-txn-1",
    );
    expect(screen.getByLabelText("Override reason")).toHaveValue(
      "Mismatched vendor",
    );
  });

  it("disables the override action when the active context lacks invoice:approve", () => {
    const { client } = makeClient({ data: {} });
    renderForm(client, ["ledger:read"]);

    // Provide a reason so only the scope gate can keep it disabled.
    fireEvent.change(screen.getByLabelText("Override reason"), {
      target: { value: "Mismatched vendor" },
    });

    expect(submitButton()).toBeDisabled();
    const gate = screen.getByRole("group", { hidden: true });
    expect(gate).toHaveAttribute("data-allowed", "false");
  });
});
