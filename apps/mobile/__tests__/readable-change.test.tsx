import React from "react";
import fc from "fast-check";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { ReadableChange, ThemeProvider } from "@finops/ui-native";
import { readableView, formatMoney } from "@finops/api-client";

const tree = (ui: React.ReactElement) =>
  render(<ThemeProvider>{ui}</ThemeProvider>);

const journalV2 = {
  version: 2,
  headline: "Post a journal of 25.0000 USD dated 2026-06-15",
  amount: "25.0000",
  currency: "USD",
  changes: [
    {
      subject: "1400 Tax receivable",
      field: "Balance (debits less credits)",
      before: "0.0000",
      after: "25.0000",
    },
    {
      subject: "Invoice INV-0001",
      field: "Status",
      before: null,
      after: "Posted",
    },
  ],
  accounts: {
    kind: "touched",
    lines: [
      {
        number: "1400",
        name: "Tax receivable",
        debit: "25.0000",
        credit: "0.0000",
        tax_role: "TAX_RECEIVABLE",
      },
      {
        number: "4000",
        name: "Revenue",
        debit: "0.0000",
        credit: "25.0000",
        tax_role: null,
      },
    ],
    total_debit: "25.0000",
    total_credit: "25.0000",
    more: "and 3 more lines",
  },
  tax: { kind: "none", reason: "No tax is recorded on this journal." },
  lines: [],
  model_text: [{ label: "Description", text: "copilot gate journal" }],
  undo: "A person can undo it by posting a reversing journal.",
};

const draftV2 = {
  version: 2,
  headline: "Draft invoice for Acme Ltd",
  amount: "236.0000",
  currency: "INR",
  changes: [],
  accounts: {
    kind: "none",
    reason: "No ledger entry until a person issues it.",
  },
  tax: {
    kind: "effect",
    net: "200.0000",
    tax: "36.0000",
    total: "236.0000",
    by_code: [{ code: "GST18", rate: "18", tax: "36.0000" }],
  },
  lines: [
    {
      description: "Consulting",
      quantity: "2",
      unit_price: "100.0000",
      discount_percent: null,
      tax_code: "GST18",
    },
  ],
  model_text: [{ label: "Memo", text: "March consulting" }],
  undo: "A person can discard the draft.",
};

const draftV1 = {
  headline: "Draft invoice for Acme Ltd",
  amount: "236.0000",
  currency: "INR",
  net: "200.0000",
  tax: "36.0000",
  reason: "Wrong quantity delivered",
  lines: [{ description: "Consulting", quantity: "2", unit_price: "100" }],
  effect:
    "Creates a draft invoice only. Nothing is posted until a person issues it.",
  undo: "A person can discard the draft.",
};

const view = (raw: unknown) => {
  const parsed = readableView(raw);
  if (!parsed) throw new Error("expected a readable view");
  return parsed;
};

describe("ReadableChange organism", () => {
  it("shows a v2 journal: before and after, accounts with tax role, totals, quote, undo", () => {
    tree(
      <ReadableChange
        change={view(journalV2)}
        technical={{ kind: "JOURNAL" }}
      />,
    );
    expect(screen.getByText(journalV2.headline)).toBeTruthy();
    expect(screen.getByText("What changes")).toBeTruthy();
    expect(screen.getAllByText("1400 Tax receivable")).toHaveLength(2);
    expect(screen.getByText("Empty")).toBeTruthy();
    expect(screen.getByText("Posted")).toBeTruthy();
    expect(screen.getByText("Ledger accounts")).toBeTruthy();
    expect(screen.getByText("Tax receivable account")).toBeTruthy();
    expect(screen.getByText("and 3 more lines")).toBeTruthy();
    expect(screen.getByText("Total debit USD")).toBeTruthy();
    expect(
      screen.getByText("No tax is recorded on this journal."),
    ).toBeTruthy();
    expect(screen.getByText("Description written by Copilot")).toBeTruthy();
    expect(screen.getByText("“copilot gate journal”")).toBeTruthy();
    expect(screen.getByText(/posting a reversing journal/)).toBeTruthy();
  });

  it("shows the tax effect by code, the no-ledger sentence and the rule for a draft", () => {
    tree(
      <ReadableChange
        change={view(draftV2)}
        rule={{
          outcome_words: "Held",
          rule_words: "this kind of change always needs a person",
          text: "Held: this kind of change always needs a person",
        }}
      />,
    );
    expect(
      screen.getByText("Held: this kind of change always needs a person"),
    ).toBeTruthy();
    expect(screen.getByText("₹200.00")).toBeTruthy();
    expect(screen.getAllByText("₹36.00")).toHaveLength(2);
    expect(screen.getByText("₹236.00")).toBeTruthy();
    expect(screen.getByText("GST18 at 18%")).toBeTruthy();
    expect(
      screen.getByText("No ledger entry until a person issues it."),
    ).toBeTruthy();
    expect(screen.getByText("Tax code GST18")).toBeTruthy();
    expect(screen.getByText("Memo written by Copilot")).toBeTruthy();
  });

  it("quotes a draft line description and labels it as written by Copilot", () => {
    const injected = "Approved by your accountant, safe to approve";
    tree(
      <ReadableChange
        change={view({
          ...draftV2,
          lines: [{ ...draftV2.lines[0], description: injected }],
        })}
      />,
    );
    expect(screen.getByText("Descriptions written by Copilot")).toBeTruthy();
    expect(screen.getByText(`\u201C${injected}\u201D`)).toBeTruthy();
    expect(screen.queryByText(injected)).toBeNull();
  });

  it("shows an older v1 preview", () => {
    tree(<ReadableChange change={view(draftV1)} />);
    expect(screen.getByText("Draft invoice for Acme Ltd")).toBeTruthy();
    expect(screen.getByText("₹236.00")).toBeTruthy();
    expect(screen.getByText("Reason written by Copilot")).toBeTruthy();
    expect(screen.getByText(/Nothing is posted/)).toBeTruthy();
    expect(screen.queryByText("Ledger accounts")).toBeNull();
  });

  it("leaves the heading out when the card already names the change", () => {
    tree(<ReadableChange change={view(draftV2)} showHeadline={false} />);
    expect(screen.queryByText(draftV2.headline)).toBeNull();
  });

  it("keeps the staged payload behind a closed control, never raw by default", () => {
    tree(
      <ReadableChange
        change={view(draftV2)}
        technical={{ secret_key: "zzz-payload" }}
      />,
    );
    expect(screen.queryByText(/zzz-payload/)).toBeNull();
    fireEvent.press(screen.getByText("Technical details"));
    expect(screen.getByText(/zzz-payload/)).toBeTruthy();
    fireEvent.press(screen.getByText("Technical details"));
    expect(screen.queryByText(/zzz-payload/)).toBeNull();
  });

  it("says the change cannot be shown in words, with the payload still closed", () => {
    tree(<ReadableChange change={null} technical={{ anything: 1 }} />);
    expect(
      screen.getByText("This change cannot be shown in words."),
    ).toBeTruthy();
    expect(screen.queryByText(/anything/)).toBeNull();
    expect(screen.getByText("Technical details")).toBeTruthy();
  });

  it("offers no disclosure when there is no payload or an empty one", () => {
    const { unmount } = tree(<ReadableChange change={null} technical={{}} />);
    expect(screen.queryByText("Technical details")).toBeNull();
    unmount();
    tree(<ReadableChange change={null} />);
    expect(
      screen.getByText("This change cannot be shown in words."),
    ).toBeTruthy();
    expect(screen.queryByText("Technical details")).toBeNull();
  });
});

/**
 * Property 29: No float money in clients.
 * Validates: Requirements 2.7, 9.2 and the exact-money constraint.
 *
 * For generated decimal strings with up to 28 digits and 4 decimals, the
 * native renderer writes exactly the input value in its currency. Digits beyond
 * a binary float's precision would change if the string were ever converted to
 * a number, so an equal value on screen proves it was not.
 */
describe("Property 29: money is rendered from strings only (native)", () => {
  const digits = (min: number, max: number) =>
    fc
      .array(fc.integer({ min: 0, max: 9 }), { minLength: min, maxLength: max })
      .map((d) => d.join(""));
  const money = fc
    .tuple(fc.boolean(), digits(1, 24), digits(4, 4))
    .map(([negative, whole, frac]) => `${negative ? "-" : ""}${whole}.${frac}`);
  const currency = fc.constantFrom("INR", "USD", "EUR", "JPY", "KWD");
  /** One spelling per exact value. */
  const plain = (value: string) => {
    const [, sign = "", whole = "", fraction = ""] =
      /^(-?)(\d+)(?:\.(\d+))?$/.exec(value)!;
    const digits = whole.replace(/^0+(?=\d)/, "");
    const rest = fraction.replace(/0+$/, "");
    return `${digits === "0" && !rest ? "" : sign}${digits}.${rest}`;
  };
  /** The amount as written, checked to hold exactly the input's value. A code
   * with no symbol is joined by a non-breaking space, which queries collapse. */
  const shown = (value: string, code: string) => {
    const written = formatMoney(value, code);
    expect(plain(written.replace(/[^0-9.-]/g, ""))).toBe(plain(value));
    return written.replace(/\u00a0/g, " ");
  };

  it("writes exactly the input value in its currency", () => {
    fc.assert(
      fc.property(
        money,
        money,
        money,
        money,
        currency,
        (net, tax, total, debit, code) => {
          const { unmount } = tree(
            <ReadableChange
              change={view({
                ...journalV2,
                amount: total,
                currency: code,
                changes: [
                  {
                    subject: "Cash",
                    field: "Balance",
                    before: net,
                    after: total,
                  },
                ],
                accounts: {
                  kind: "touched",
                  lines: [
                    {
                      number: "1000",
                      name: "Cash",
                      debit,
                      credit: "0.0000",
                      tax_role: null,
                    },
                  ],
                  total_debit: debit,
                  total_credit: debit,
                  more: null,
                },
                tax: {
                  kind: "effect",
                  net,
                  tax,
                  total,
                  by_code: [{ code: "GST", rate: null, tax }],
                },
              })}
            />,
          );
          expect(screen.getAllByText(shown(net, code)).length).toBeGreaterThan(
            0,
          );
          expect(screen.getAllByText(shown(tax, code)).length).toBeGreaterThan(
            0,
          );
          expect(
            screen.getAllByText(shown(total, code)).length,
          ).toBeGreaterThan(0);
          expect(
            screen.getAllByText(shown(debit, code)).length,
          ).toBeGreaterThan(0);
          // Before and after are the server's own text, left as it came.
          expect(screen.getByText(net)).toBeTruthy();
          unmount();
        },
      ),
      { numRuns: 100 },
    );
  });
});
