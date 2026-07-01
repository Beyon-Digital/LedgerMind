import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { type Client, Provider as UrqlProvider } from "urql";
import { CombinedError } from "urql";
import { describe, expect, it } from "vitest";

import AccountsPage from "./page";
import {
  isRenderableAccount,
  selectRenderableAccounts,
} from "./account-selection";
import { AuthSessionProvider } from "@/lib/auth/session";
import { TenantContextProvider } from "@/lib/auth/tenant-context";
import type { AccountBalance, MonetaryString, Result } from "@/lib/graphql/types";

/**
 * Unit tests for the Account_Balances_View (Requirements 4.1–4.5).
 *
 * Covers: rendering the three displayed fields with the formatted balance
 * (4.1, 4.2), the empty-state for an empty list rather than an error (4.3),
 * omission of accounts missing a field (4.4), and the error state + retry that
 * never shows stale balances (4.5). The universal omission coverage lives in
 * the Property 6 test (task 7.2).
 */

const m = (s: string): MonetaryString => s as MonetaryString;

function account(partial: Partial<AccountBalance>): AccountBalance {
  return {
    accountId: partial.accountId ?? "id",
    accountNumber: partial.accountNumber ?? "1000",
    accountName: partial.accountName ?? "Cash",
    balance: partial.balance ?? m("1200.0000"),
  };
}

/** URL-safe base64 (no padding), mirroring a JWT segment. */
function base64Url(input: string): string {
  return Buffer.from(input, "utf-8")
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

function makeToken(): string {
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const payload = base64Url(
    JSON.stringify({
      active_tenant_context: "tenant-a",
      tenant_mappings: [
        { tenant_id: "tenant-a", label: "Acme", scopes: ["ledger:read"] },
      ],
    }),
  );
  return `${header}.${payload}.sig`;
}

/**
 * A fake urql `Client` whose `query().toPromise()` resolves to a sequence of
 * outcomes (the last one repeats), so a retry can observe a different result.
 */
function makeClient(
  outcomes: Array<{ data?: unknown; error?: CombinedError }>,
): Client {
  let call = 0;
  return {
    query: () => {
      const outcome = outcomes[Math.min(call, outcomes.length - 1)];
      call += 1;
      return { toPromise: async () => outcome };
    },
  } as unknown as Client;
}

function renderPage(client: Client): void {
  render(
    <UrqlProvider value={client}>
      <AuthSessionProvider token={makeToken()}>
        <TenantContextProvider>
          <AccountsPage />
        </TenantContextProvider>
      </AuthSessionProvider>
    </UrqlProvider>,
  );
}

describe("selectRenderableAccounts (Req 4.4)", () => {
  it("keeps complete accounts and omits ones missing a field", () => {
    const complete = account({ accountNumber: "1000", accountName: "Cash" });
    const noNumber = account({ accountNumber: "", accountName: "Cash" });
    const noName = account({ accountNumber: "2000", accountName: "" });
    const noBalance = account({ balance: m("") });

    expect(isRenderableAccount(complete)).toBe(true);
    expect(isRenderableAccount(noNumber)).toBe(false);
    expect(isRenderableAccount(noName)).toBe(false);
    expect(isRenderableAccount(noBalance)).toBe(false);
    expect(selectRenderableAccounts([complete, noNumber, noName, noBalance])).toEqual([
      complete,
    ]);
  });
});

describe("AccountsPage", () => {
  it("renders accountNumber, accountName, and formatted balance (Req 4.1, 4.2)", async () => {
    const data: Result<AccountBalance[]> = {
      ok: true,
      data: [account({ accountNumber: "1000", accountName: "Cash", balance: m("1200") })],
    };
    renderPage(makeClient([{ data: { getAccountBalances: data.data } }]));

    expect(await screen.findByText("Cash")).toBeInTheDocument();
    expect(screen.getByText("1000")).toBeInTheDocument();
    // formatMoney renders grouped, fixed 4-dp.
    expect(screen.getByText("1,200.0000")).toBeInTheDocument();
  });

  it("shows an empty-state, not an error, for an empty list (Req 4.3)", async () => {
    renderPage(makeClient([{ data: { getAccountBalances: [] } }]));

    expect(
      await screen.findByText(/no account balances to display/i),
    ).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("omits accounts missing a field rather than placeholdering them (Req 4.4)", async () => {
    renderPage(
      makeClient([
        {
          data: {
            getAccountBalances: [
              { accountId: "a", accountNumber: "1000", accountName: "Cash", balance: "10" },
              { accountId: "b", accountNumber: "2000", accountName: "", balance: "20" },
            ],
          },
        },
      ]),
    );

    expect(await screen.findByText("Cash")).toBeInTheDocument();
    // The incomplete account is omitted entirely — its number never renders.
    expect(screen.queryByText("2000")).not.toBeInTheDocument();
  });

  it("shows an error state with retry and recovers without stale data (Req 4.5)", async () => {
    const networkError = new CombinedError({ networkError: new Error("offline") });
    const client = makeClient([
      { error: networkError },
      { data: { getAccountBalances: [account({ accountName: "Recovered" })] } },
    ]);
    renderPage(client);

    const retry = await screen.findByRole("button", { name: /retry/i });
    expect(screen.getByRole("alert")).toBeInTheDocument();

    fireEvent.click(retry);

    await waitFor(() => {
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    });
    expect(screen.getByText("Recovered")).toBeInTheDocument();
  });
});
