import { cleanup, fireEvent, render, within } from "@testing-library/react";
import fc from "fast-check";
import { describe, it } from "vitest";
import { type Client, Provider as UrqlProvider } from "urql";

import JournalEntryForm from "./journal-entry-form";
import { OverlayProvider } from "./overlay-provider";
import { AuthSessionProvider } from "../lib/auth/session";
import { TenantContextProvider } from "../lib/auth/tenant-context";
import { addMoney, equalsMoney, type MonetaryString } from "../lib/money/decimal";

/**
 * Property-based test for Property 10 of the web-application spec.
 *
 * # Feature: web-application, Property 10: The journal-entry submit gate equals exact-decimal balance
 *
 * *For any* set of journal lines, the `Journal_Entry_Form` submit control is
 * enabled iff the `Decimal_Engine` debit total equals the credit total.
 *
 * **Validates: Requirements 8.2, 8.3**
 *
 * The gate is driven end-to-end through the real component: a set of generated
 * debit/credit `Monetary_String` amounts is typed into the rendered form, and
 * the submit control's enabled state is compared against the independent
 * exact-decimal balance computed directly through the `Decimal_Engine`
 * (`addMoney` + `equalsMoney`). The active `Tenant_Mapping` carries
 * `ledger:write`, so the scope gate (Property 9) is always satisfied and cannot
 * confound the balance gate under test.
 */

/** URL-safe base64 (no padding), mirroring a JWT segment. */
function base64Url(input: string): string {
  return Buffer.from(input, "utf-8")
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/** A token whose active tenant holds `ledger:write` (scope gate always open). */
function makeToken(scopes: readonly string[]): string {
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const payload = base64Url(
    JSON.stringify({
      active_tenant_context: "tenant-a",
      tenant_mappings: [{ tenant_id: "tenant-a", label: "Acme", scopes: [...scopes] }],
    }),
  );
  return `${header}.${payload}.sig`;
}

/** A no-op urql client — this property never submits, only reads the gate. */
function makeClient(): Client {
  return {
    mutation: () => ({ toPromise: async () => ({ data: {} }) }),
  } as unknown as Client;
}

/**
 * One journal line's amounts. `""` is a valid empty field the form reads as
 * `"0"`; the pool promotes exact-decimal collisions (e.g. `0.1 + 0.2 === 0.3`,
 * `"100" === "100.0000"`) so balanced cases are well represented, while the
 * random generator covers extreme magnitudes and both signs.
 */
const AMOUNT_POOL = [
  "0",
  "0.1",
  "0.2",
  "0.3",
  "50",
  "50.0000",
  "100",
  "100.0000",
  "1200.5000",
  "25",
  "-25.0000",
] as const;

const randomDecimalArb = fc
  .tuple(fc.boolean(), fc.nat(99_999_999), fc.nat(9_999))
  .map(([negative, intPart, frac]) =>
    `${negative ? "-" : ""}${intPart}.${String(frac).padStart(4, "0")}`,
  );

const amountArb = fc.oneof(
  { weight: 1, arbitrary: fc.constant("") },
  { weight: 3, arbitrary: fc.constantFrom(...AMOUNT_POOL) },
  { weight: 2, arbitrary: randomDecimalArb },
);

interface GeneratedLine {
  debitAmount: string;
  creditAmount: string;
}

const linesArb = fc.array(
  fc.record<GeneratedLine>({ debitAmount: amountArb, creditAmount: amountArb }),
  { minLength: 1, maxLength: 5 },
);

/** Mirror the form's `readAmount`: an empty field contributes exactly `"0"`. */
function toAmount(raw: string): MonetaryString {
  return (raw.trim() === "" ? "0" : raw) as MonetaryString;
}

/** Independent exact-decimal balance oracle via the Decimal_Engine (Req 8.3). */
function isBalanced(lines: readonly GeneratedLine[]): boolean {
  const debits = lines.map((l) => toAmount(l.debitAmount));
  const credits = lines.map((l) => toAmount(l.creditAmount));
  return equalsMoney(addMoney(debits), addMoney(credits));
}

/**
 * Whether a control is effectively disabled: its own `disabled`, or an
 * ancestor disabled `<fieldset>` (jsdom does not propagate fieldset-disabled to
 * a descendant button's `.disabled`).
 */
function isEffectivelyDisabled(button: HTMLButtonElement): boolean {
  if (button.disabled) {
    return true;
  }
  const fieldset = button.closest("fieldset");
  return fieldset !== null && fieldset.hasAttribute("disabled");
}

function renderForm() {
  return render(
    <UrqlProvider value={makeClient()}>
      <AuthSessionProvider token={makeToken(["ledger:write"])}>
        <TenantContextProvider>
          <OverlayProvider>
            <JournalEntryForm onClose={() => {}} />
          </OverlayProvider>
        </TenantContextProvider>
      </AuthSessionProvider>
    </UrqlProvider>,
  );
}

describe("Property 10: The journal-entry submit gate equals exact-decimal balance", () => {
  it("# Feature: web-application, Property 10: The journal-entry submit gate equals exact-decimal balance", () => {
    fc.assert(
      fc.property(linesArb, (lines) => {
        const { container, getByRole, unmount } = renderForm();
        try {
          const scope = within(container);

          // The form starts with one line; add the rest to match the input set.
          const addLine = getByRole("button", { name: "Add line" });
          for (let i = 1; i < lines.length; i += 1) {
            fireEvent.click(addLine);
          }

          // Type each generated amount into its line's debit/credit fields.
          lines.forEach((line, index) => {
            const debit = container.querySelector<HTMLInputElement>(
              `#je-debit-${index}`,
            );
            const credit = container.querySelector<HTMLInputElement>(
              `#je-credit-${index}`,
            );
            if (debit === null || credit === null) {
              throw new Error(`missing inputs for line ${index}`);
            }
            fireEvent.change(debit, { target: { value: line.debitAmount } });
            fireEvent.change(credit, { target: { value: line.creditAmount } });
          });

          const submit = scope.getByRole("button", {
            name: /Book entry|Booking/,
          }) as HTMLButtonElement;

          // The gate must be open (enabled) iff the exact-decimal totals match.
          const enabled = !isEffectivelyDisabled(submit);
          return enabled === isBalanced(lines);
        } finally {
          unmount();
        }
      }),
      { numRuns: 100 },
    );

    cleanup();
  });
});
