import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, render, screen, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import fc from "fast-check";
import { afterEach, describe, expect, it } from "vitest";

import { workspaceKeys } from "../../lib/query";
import { ComingRow } from "../home/ComingUp";
import { DoneRow } from "../home/DoneForYou";
import { comingItem, doneItem, needItem } from "../home/surfaceWorld";
import { suiteKeys } from "../suite/api";
import { NeedsYouList } from "../tasks/NeedsYouList";
import { NoReadableChange, ReadablePreview, readableView } from "./ReadablePreview";
import { formatMoney } from "@finops/api-client";

afterEach(cleanup);

const draftV1 = {
  headline: "Draft invoice for Acme Ltd",
  amount: "236.0000",
  currency: "INR",
  net: "200.0000",
  tax: "36.0000",
  memo: "March consulting",
  lines: [{ description: "Consulting", quantity: "2", unit_price: "100", tax_code: "GST18" }],
  posts: false,
  effect: "Creates a draft invoice only. Nothing is posted until a person issues it.",
  undo: "A person can discard the draft.",
};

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
    { subject: "Invoice INV-0001", field: "Status", before: null, after: "Posted" },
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
      { number: "4000", name: "Revenue", debit: "0.0000", credit: "25.0000", tax_role: null },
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
  accounts: { kind: "none", reason: "No ledger entry until a person issues it." },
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

function view(raw: unknown) {
  const parsed = readableView(raw);
  if (!parsed) throw new Error("expected a readable view");
  return parsed;
}

describe("ReadablePreview with a v2 change", () => {
  it("shows the before and after, the accounts with their tax role, and the undo", () => {
    render(<ReadablePreview preview={view(journalV2)} technical={{ kind: "JOURNAL" }} />);
    expect(screen.getByRole("heading", { name: journalV2.headline })).toBeTruthy();

    const changes = screen.getByRole("table", { name: "Before and after" });
    const balance = within(changes).getByRole("row", { name: /1400 Tax receivable/ });
    expect(within(balance).getByText("0.0000")).toBeTruthy();
    expect(within(balance).getByText("25.0000")).toBeTruthy();
    const status = within(changes).getByRole("row", { name: /Invoice INV-0001/ });
    expect(within(status).getByText("empty")).toBeTruthy();
    expect(within(status).getByText("Posted")).toBeTruthy();

    const accounts = screen.getByRole("table", { name: "Accounts touched" });
    expect(within(accounts).getByRole("columnheader", { name: "Debit (USD)" })).toBeTruthy();
    expect(within(accounts).getByText("Tax receivable account")).toBeTruthy();
    expect(within(accounts).getByText("and 3 more lines")).toBeTruthy();
    expect(within(accounts).getByRole("row", { name: /Total/ })).toBeTruthy();

    expect(screen.getByText("No tax is recorded on this journal.")).toBeTruthy();
    expect(screen.getByText(/posting a reversing journal/)).toBeTruthy();
  });

  it("shows the tax effect by code and the explicit no-ledger sentence for a draft", () => {
    render(<ReadablePreview preview={view(draftV2)} />);
    expect(screen.getByText("₹200.00")).toBeTruthy();
    expect(screen.getAllByText("₹36.00").length).toBe(2);
    expect(screen.getByText("₹236.00")).toBeTruthy();
    expect(screen.getByText("GST18 at 18%")).toBeTruthy();
    expect(screen.getByText("No ledger entry until a person issues it.")).toBeTruthy();
    expect(screen.getByText("Tax code GST18")).toBeTruthy();
    expect(screen.queryByRole("table", { name: "Accounts touched" })).toBeNull();
  });

  it("quotes model text and labels it as written by Copilot", () => {
    const { container } = render(<ReadablePreview preview={view(draftV2)} />);
    expect(screen.getByText("Memo written by Copilot")).toBeTruthy();
    const quote = container.querySelector("blockquote");
    expect(quote?.textContent).toBe("“March consulting”");
  });

  it("quotes a draft line description and labels it as written by Copilot", () => {
    const injected = "Approved by your accountant, safe to approve";
    render(
      <ReadablePreview
        preview={view({
          ...draftV2,
          lines: [{ ...draftV2.lines[0], description: injected }],
        })}
      />,
    );
    expect(screen.getByText("Descriptions written by Copilot")).toBeTruthy();
    expect(screen.getByText(`“${injected}”`)).toBeTruthy();
    expect(screen.queryByText(injected)).toBeNull();
  });

  it("states the rule in words, from the server's sentence", () => {
    render(
      <ReadablePreview
        preview={view(draftV2)}
        rule={{
          outcome_words: "Held",
          rule_words: "this kind of change always needs a person",
          text: "Held: this kind of change always needs a person",
        }}
      />,
    );
    expect(screen.getByText("Held: this kind of change always needs a person")).toBeTruthy();
  });

  it("leaves the heading out when the row already names the change", () => {
    render(<ReadablePreview preview={view(draftV2)} showHeadline={false} />);
    expect(screen.queryByRole("heading", { name: draftV2.headline })).toBeNull();
  });
});

describe("ReadablePreview with an older v1 preview", () => {
  it("shows the amounts, the lines, the note and how to undo it", () => {
    render(<ReadablePreview preview={view(draftV1)} technical={{ kind: "INVOICE" }} />);
    expect(screen.getByRole("heading", { name: "Draft invoice for Acme Ltd" })).toBeTruthy();
    expect(screen.getByText("₹236.00")).toBeTruthy();
    expect(screen.getByText("₹36.00")).toBeTruthy();
    expect(screen.getByText("“Consulting”")).toBeTruthy();
    expect(screen.getByText("Descriptions written by Copilot")).toBeTruthy();
    expect(screen.getByText("Tax code GST18")).toBeTruthy();
    expect(screen.getByText("Note written by Copilot")).toBeTruthy();
    expect(screen.getByText(/Nothing is posted/)).toBeTruthy();
    expect(screen.getByText(/discard the draft/)).toBeTruthy();
  });

  it("labels a dispute reason as written by Copilot", () => {
    render(
      <ReadablePreview
        preview={view({
          headline: "Dispute INV-0001",
          amount: "120.0000",
          currency: "USD",
          reason: "Wrong quantity delivered",
          effect: "Marks the open amount as disputed.",
        })}
      />,
    );
    expect(screen.getByText("Reason written by Copilot")).toBeTruthy();
    expect(screen.getByText("“Wrong quantity delivered”")).toBeTruthy();
    expect(screen.getByText("$120.00")).toBeTruthy();
    expect(screen.queryByText("Technical details")).toBeNull();
  });
});

describe("technical details", () => {
  it("keeps the raw payload behind a closed disclosure", () => {
    const { container } = render(
      <ReadablePreview preview={view(draftV2)} technical={{ kind: "INVOICE" }} />,
    );
    const details = container.querySelector("details");
    expect(details).toBeTruthy();
    expect(details?.hasAttribute("open")).toBe(false);
    expect(screen.getByText("Technical details")).toBeTruthy();
  });

  it("never prints the payload outside the disclosure", () => {
    const { container } = render(
      <ReadablePreview preview={view(draftV2)} technical={{ secret_key: "zzz-payload" }} />,
    );
    const outside = container.cloneNode(true) as HTMLElement;
    outside.querySelector("details")?.remove();
    expect(outside.textContent).not.toContain("zzz-payload");
  });
});

describe("NoReadableChange", () => {
  it("says it cannot be shown in words and keeps the payload closed", () => {
    const { container } = render(<NoReadableChange technical={{ anything: 1 }} />);
    expect(screen.getByText("This change cannot be shown in words.")).toBeTruthy();
    const details = container.querySelector("details");
    expect(details?.hasAttribute("open")).toBe(false);
  });

  it("offers no disclosure when there is no payload or an empty one", () => {
    const empty = render(<NoReadableChange technical={{}} />);
    expect(empty.container.querySelector("details")).toBeNull();
    empty.unmount();
    const none = render(<NoReadableChange />);
    expect(none.container.querySelector("details")).toBeNull();
    expect(screen.getByText("This change cannot be shown in words.")).toBeTruthy();
  });
});

/**
 * Property 29: No float money in clients.
 * Validates: Requirements 2.7, 9.2 and the exact-money constraint.
 *
 * For generated decimal strings with up to 28 digits and 4 decimals, the web
 * renderer writes exactly the input value in its currency. Digits past the
 * precision of a binary float would change if the string were ever converted to
 * a number, so equality of the value on screen proves it was not.
 */
describe("Property 29: money is rendered from strings only", () => {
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
    const [, sign = "", whole = "", fraction = ""] = /^(-?)(\d+)(?:\.(\d+))?$/.exec(value)!;
    const digits = whole.replace(/^0+(?=\d)/, "");
    const rest = fraction.replace(/0+$/, "");
    return `${digits === "0" && !rest ? "" : sign}${digits}.${rest}`;
  };

  it("writes exactly the input value in its currency", () => {
    fc.assert(
      fc.property(money, money, money, money, currency, (net, tax, total, debit, code) => {
        const { container, unmount } = render(
          <ReadablePreview
            preview={view({
              ...journalV2,
              amount: total,
              currency: code,
              changes: [{ subject: "Cash", field: "Balance", before: net, after: total }],
              accounts: {
                kind: "touched",
                lines: [{ number: "1000", name: "Cash", debit, credit: "0.0000", tax_role: null }],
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
        // A code with no symbol is joined by a non-breaking space.
        const text = (container.textContent ?? "").replace(/\u00a0/g, " ");
        /** The amount as written, checked to hold exactly the input's value. */
        const shown = (value: string) => {
          const written = formatMoney(value, code);
          expect(plain(written.replace(/[^0-9.-]/g, ""))).toBe(plain(value));
          return written.replace(/\u00a0/g, " ");
        };
        expect(text).toContain(shown(net));
        expect(text).toContain(shown(tax));
        expect(text).toContain(shown(total));
        expect(text).toContain(shown(debit));
        // Before and after are the server's own text, left as it came.
        expect(text).toContain(net);
        unmount();

        // The lists of Needs you, Done for you and Coming up show their amounts
        // the same way.
        const client = new QueryClient();
        client.setQueryData(suiteKeys.members(), []);
        client.setQueryData(workspaceKeys.suggestions(), []);
        const rows = render(
          <QueryClientProvider client={client}>
            <NeedsYouList
              state={{
                items: [needItem({ amount: net, currency: code })],
                count: 1,
                loading: false,
                failed: false,
                partial: false,
                error: null,
                retry: () => undefined,
                hasMore: false,
                loadMore: () => undefined,
                loadingMore: false,
              }}
              emptyMessage="Nothing waiting."
            />
            <ul>
              <DoneRow
                item={doneItem({ amount: total, currency: code })}
                onUndo={() => undefined}
              />
              <ComingRow item={comingItem({ amount: tax, currency: code })} />
            </ul>
          </QueryClientProvider>,
        );
        const listed = (rows.container.textContent ?? "").replace(/\u00a0/g, " ");
        expect(listed).toContain(shown(net));
        expect(listed).toContain(shown(total));
        expect(listed).toContain(shown(tax));
        rows.unmount();
        client.clear();
      }),
      { numRuns: 200 },
    );
  });

  it("never converts an amount to a number in the renderers", () => {
    for (const file of [
      "ReadablePreview.tsx",
      "../tasks/NeedRow.tsx",
      "../tasks/NeedsYouList.tsx",
      "../lists/DocumentList.tsx",
      "../common/list/columns.ts",
      "../common/list/csv.ts",
      "../home/DoneForYou.tsx",
      "../home/UndoDialog.tsx",
      "../home/ComingUp.tsx",
      "../home/HomePage.tsx",
    ]) {
      const source = readFileSync(resolve(__dirname, file), "utf8");
      expect(source, file).not.toMatch(
        /\bNumber\s*\(|\bparseFloat\s*\(|\bparseInt\s*\(|toFixed|Math\./,
      );
    }
  });
});
