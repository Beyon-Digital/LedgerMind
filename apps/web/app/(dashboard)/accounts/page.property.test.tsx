import { cleanup, render, waitFor } from "@testing-library/react";
import fc from "fast-check";
import { describe, expect, it } from "vitest";
import { Provider, type Client } from "urql";

import AccountsPage from "./page";

/**
 * # Feature: web-application, Property 6: Account balances omit incomplete accounts
 *
 * *For any* list returned by `getAccountBalances`, the rendered set is exactly
 * those accounts having all of `accountNumber`, `accountName`, and `balance`; an
 * account missing any of those fields is omitted rather than rendered with
 * placeholder values.
 *
 * **Validates: Requirements 4.4**
 *
 * The money codec (`decodeAccountBalance`) decodes an absent/non-string field to
 * the empty string, so a "missing" field is modelled here by simply omitting it
 * from the raw API node. Each account is tagged with a unique, index-derived
 * `accountNumber` (`AN-<i>`) when that field is present, so the multiset of
 * rendered account-number cells can be compared for *exact* set equality against
 * the complete accounts — proving both that incomplete accounts are omitted and
 * that no placeholder row leaks through.
 */

/** A non-empty, valid exact-decimal balance string (never `""`). */
const balanceArb: fc.Arbitrary<string> = fc
  .integer({ min: -99_999_999, max: 99_999_999 })
  .map((n) => `${n}.0000`);

/**
 * One account spec: independent presence flags for each of the three displayed
 * fields, plus a concrete balance value to use when `balance` is present. Random
 * presence across a list reliably mixes complete and incomplete accounts.
 */
const accountSpecArb = fc.record({
  hasNumber: fc.boolean(),
  hasName: fc.boolean(),
  hasBalance: fc.boolean(),
  balanceValue: balanceArb,
});

type AccountSpec = {
  hasNumber: boolean;
  hasName: boolean;
  hasBalance: boolean;
  balanceValue: string;
};

const listArb = fc.array(accountSpecArb, { minLength: 0, maxLength: 12 });

/**
 * Build the raw `getAccountBalances` API node for a spec at index `i`. A field
 * that is "missing" is simply omitted (the codec decodes it to `""`); a present
 * field carries a unique, index-derived value so rendered rows are identifiable.
 */
function toRawNode(spec: AccountSpec, index: number): Record<string, unknown> {
  const node: Record<string, unknown> = { accountId: `id-${index}` };
  if (spec.hasNumber) {
    node.accountNumber = `AN-${index}`;
  }
  if (spec.hasName) {
    node.accountName = `Name-${index}`;
  }
  if (spec.hasBalance) {
    node.balance = spec.balanceValue;
  }
  return node;
}

/** Minimal urql `Client` stub whose `getAccountBalances` query resolves to `raws`. */
function makeClient(raws: unknown[]): Client {
  return {
    query: () => ({
      toPromise: () =>
        Promise.resolve({ data: { getAccountBalances: raws } }),
    }),
  } as unknown as Client;
}

describe("# Feature: web-application, Property 6: Account balances omit incomplete accounts", () => {
  it("renders exactly the accounts having all of accountNumber/accountName/balance, omitting incomplete ones", async () => {
    await fc.assert(
      fc.asyncProperty(listArb, async (specs) => {
        const raws = specs.map(toRawNode);

        // An account is renderable iff it carries all three displayed fields.
        const expectedNumbers: string[] = [];
        specs.forEach((spec, index) => {
          if (spec.hasNumber && spec.hasName && spec.hasBalance) {
            expectedNumbers.push(`AN-${index}`);
          }
        });

        const { container, unmount } = render(
          <Provider value={makeClient(raws)}>
            <AccountsPage />
          </Provider>,
        );

        try {
          // Wait until the async fetch resolves and the loading state clears.
          await waitFor(() => {
            expect(container.textContent ?? "").not.toContain(
              "Loading account balances",
            );
          });

          if (expectedNumbers.length === 0) {
            // No complete account → empty-state, not an error, and no data rows.
            expect(container.textContent ?? "").toContain(
              "No account balances",
            );
            expect(container.querySelectorAll("tbody tr").length).toBe(0);
            return;
          }

          // The DataTable prepends a selection-checkbox column, so identify the
          // account-number cell by its unique `AN-<i>` tag rather than position.
          const rows = Array.from(container.querySelectorAll("tbody tr"));
          const renderedNumbers = rows.map((row) => {
            const cell = Array.from(row.querySelectorAll("td")).find((td) =>
              /^AN-\d+$/.test((td.textContent ?? "").trim()),
            );
            return (cell?.textContent ?? "").trim();
          });

          // Exact set equality: the rendered set equals exactly the complete
          // accounts — incomplete accounts are omitted, not placeholdered.
          expect(renderedNumbers.slice().sort()).toEqual(
            expectedNumbers.slice().sort(),
          );
        } finally {
          unmount();
          cleanup();
        }
      }),
      { numRuns: 100 },
    );
  });
});
