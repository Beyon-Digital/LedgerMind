/**
 * The readable form of an AI write: what changes, for whom, how much, which
 * ledger accounts it touches, the tax effect, the rule that decided it and how
 * to undo it. The server builds this (v2); an older stored preview (v1) is
 * upgraded to the same shape by `readableView`. The raw payload never shows
 * unless a person opens the closed "Technical details".
 *
 * Money is an exact string end to end: every amount is written by `formatMoney`
 * (grouped, in its currency, never rounded or converted to a number). Sentences
 * and before/after text the server wrote are shown as they came.
 */
import * as React from "react";
import { formatMoney, type ReadableView, type RuleWords } from "@finops/api-client";

export { readableView } from "@finops/api-client";
export type { ReadableView } from "@finops/api-client";

const TAX_ROLE_WORDS = {
  TAX_PAYABLE: "Tax payable account",
  TAX_RECEIVABLE: "Tax receivable account",
} as const;

function Money({ value, currency }: { value: string; currency?: string | null }) {
  return <span className="whitespace-nowrap tabular-nums">{formatMoney(value, currency)}</span>;
}

function Empty() {
  return (
    <>
      <span aria-hidden="true">—</span>
      <span className="sr-only">empty</span>
    </>
  );
}

/** A heading above one block of the change. */
function BlockTitle({ children }: { children: React.ReactNode }) {
  return <h4 className="m-0 text-sm font-medium text-text">{children}</h4>;
}

export function ReadablePreview({
  preview,
  rule,
  technical,
  showHeadline = true,
}: {
  preview: ReadableView;
  /** The rule that allowed, held or refused the write; people only. */
  rule?: RuleWords | null;
  /** The staged payload, shown only on request. */
  technical?: unknown;
  /** A list row that already names the change leaves the heading out. */
  showHeadline?: boolean;
}): React.JSX.Element {
  const { currency, tax, accounts } = preview;
  const unit = currency ? ` (${currency})` : "";
  const hasAmounts = tax?.kind === "effect" || preview.amount !== null;
  return (
    <section aria-label="What this change does" className="flex flex-col gap-4">
      {showHeadline ? (
        <h3 className="m-0 text-xl font-semibold text-text">{preview.headline}</h3>
      ) : null}

      {rule ? <p className="m-0 text-sm font-medium text-text">{rule.text}</p> : null}

      {hasAmounts ? (
        <dl className="m-0 grid grid-cols-2 gap-x-4 gap-y-2 text-sm sm:max-w-reading">
          {tax?.kind === "effect" ? (
            <>
              <dt className="text-text-2">Before tax</dt>
              <dd className="m-0 text-right text-text">
                <Money value={tax.net} currency={currency} />
              </dd>
              <dt className="text-text-2">Tax</dt>
              <dd className="m-0 text-right text-text">
                <Money value={tax.tax} currency={currency} />
              </dd>
              {tax.by_code.map((entry) => (
                <React.Fragment key={entry.code}>
                  <dt className="pl-3 text-xs text-text-3">
                    {entry.rate ? `${entry.code} at ${entry.rate}%` : entry.code}
                  </dt>
                  <dd className="m-0 text-right text-xs text-text-2">
                    <Money value={entry.tax} currency={currency} />
                  </dd>
                </React.Fragment>
              ))}
              <dt className="font-medium text-text">Total</dt>
              <dd className="m-0 text-right font-medium text-text">
                <Money value={tax.total} currency={currency} />
              </dd>
            </>
          ) : preview.amount !== null ? (
            <>
              <dt className="font-medium text-text">Total</dt>
              <dd className="m-0 text-right font-medium text-text">
                <Money value={preview.amount} currency={currency} />
              </dd>
            </>
          ) : null}
        </dl>
      ) : null}

      {tax?.kind === "none" ? <p className="m-0 text-sm text-text-2">{tax.reason}</p> : null}

      {preview.changes.length > 0 ? (
        <div className="flex flex-col gap-2">
          <BlockTitle>What changes</BlockTitle>
          <table className="w-full border-collapse text-sm">
            <caption className="sr-only">Before and after</caption>
            <thead>
              <tr className="border-b border-border text-left text-text-2">
                <th scope="col" className="py-2 pr-2 font-medium">
                  Item
                </th>
                <th scope="col" className="py-2 pr-2 text-right font-medium">
                  Before
                </th>
                <th scope="col" className="py-2 text-right font-medium">
                  After
                </th>
              </tr>
            </thead>
            <tbody>
              {preview.changes.map((change, i) => (
                <tr key={i} className="border-b border-border align-top text-text">
                  <th scope="row" className="py-2 pr-2 text-left font-normal">
                    {change.subject}
                    <span className="block text-xs text-text-3">{change.field}</span>
                  </th>
                  <td className="py-2 pr-2 text-right tabular-nums">
                    {change.before === null ? <Empty /> : change.before}
                  </td>
                  <td className="py-2 text-right tabular-nums">
                    {change.after === null ? <Empty /> : change.after}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : null}

      {accounts?.kind === "none" ? (
        <p className="m-0 text-sm text-text-2">{accounts.reason}</p>
      ) : null}
      {accounts?.kind === "touched" ? (
        <div className="flex flex-col gap-2">
          <BlockTitle>Ledger accounts</BlockTitle>
          <table className="w-full border-collapse text-sm">
            <caption className="sr-only">Accounts touched</caption>
            <thead>
              <tr className="border-b border-border text-left text-text-2">
                <th scope="col" className="py-2 pr-2 font-medium">
                  Account
                </th>
                <th scope="col" className="py-2 pr-2 text-right font-medium">
                  {`Debit${unit}`}
                </th>
                <th scope="col" className="py-2 text-right font-medium">
                  {`Credit${unit}`}
                </th>
              </tr>
            </thead>
            <tbody>
              {accounts.lines.map((line, i) => (
                <tr key={i} className="border-b border-border align-top text-text">
                  <th scope="row" className="py-2 pr-2 text-left font-normal">
                    {line.number} {line.name}
                    {line.tax_role ? (
                      <span className="block text-xs text-text-3">
                        {TAX_ROLE_WORDS[line.tax_role]}
                      </span>
                    ) : null}
                  </th>
                  <td className="py-2 pr-2 text-right whitespace-nowrap tabular-nums">
                    {formatMoney(line.debit, currency)}
                  </td>
                  <td className="py-2 text-right whitespace-nowrap tabular-nums">
                    {formatMoney(line.credit, currency)}
                  </td>
                </tr>
              ))}
              {accounts.more ? (
                <tr className="border-b border-border text-text-2">
                  <td colSpan={3} className="py-2">
                    {accounts.more}
                  </td>
                </tr>
              ) : null}
            </tbody>
            <tfoot>
              <tr className="font-medium text-text">
                <th scope="row" className="py-2 pr-2 text-left font-medium">
                  Total
                </th>
                <td className="py-2 pr-2 text-right whitespace-nowrap tabular-nums">
                  {formatMoney(accounts.total_debit, currency)}
                </td>
                <td className="py-2 text-right whitespace-nowrap tabular-nums">
                  {formatMoney(accounts.total_credit, currency)}
                </td>
              </tr>
            </tfoot>
          </table>
        </div>
      ) : null}

      {preview.lines.length > 0 ? (
        <div className="flex flex-col gap-2">
          <BlockTitle>Lines</BlockTitle>
          <p className="m-0 text-xs text-text-3">Descriptions written by Copilot</p>
          <table className="w-full border-collapse text-sm">
            <caption className="sr-only">Lines</caption>
            <thead>
              <tr className="border-b border-border text-left text-text-2">
                <th scope="col" className="py-2 pr-2 font-medium">
                  Description
                </th>
                <th scope="col" className="py-2 pr-2 text-right font-medium">
                  Quantity
                </th>
                <th scope="col" className="py-2 text-right font-medium">
                  {`Unit price${unit}`}
                </th>
              </tr>
            </thead>
            <tbody>
              {preview.lines.map((line, i) => (
                <tr key={i} className="border-b border-border align-top text-text">
                  <td className="py-2 pr-2 break-words">
                    {`“${line.description}”`}
                    {line.tax_code ? (
                      <span className="block text-xs text-text-3">Tax code {line.tax_code}</span>
                    ) : null}
                    {line.discount_percent ? (
                      <span className="block text-xs text-text-3">
                        {line.discount_percent}% discount
                      </span>
                    ) : null}
                  </td>
                  <td className="py-2 pr-2 text-right tabular-nums">{line.quantity}</td>
                  <td className="py-2 text-right whitespace-nowrap tabular-nums">
                    {formatMoney(line.unit_price, currency)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : null}

      {preview.model_text.map((entry, i) => (
        <figure key={i} className="m-0 flex flex-col gap-1">
          <figcaption className="text-xs text-text-3">{entry.label} written by Copilot</figcaption>
          <blockquote className="m-0 border-l-2 border-border-strong pl-3 text-sm text-text whitespace-pre-wrap break-words">
            {`“${entry.text}”`}
          </blockquote>
        </figure>
      ))}

      {preview.effect || preview.undo ? (
        <div className="flex flex-col gap-1 text-sm">
          {preview.effect ? <p className="m-0 text-text">{preview.effect}</p> : null}
          {preview.undo ? <p className="m-0 text-text-2">{preview.undo}</p> : null}
        </div>
      ) : null}

      {technical !== undefined && technical !== null ? (
        <TechnicalDetails value={technical} />
      ) : null}
    </section>
  );
}

/** The raw staged payload behind a closed disclosure. */
export function TechnicalDetails({ value }: { value: unknown }): React.JSX.Element | null {
  const json = stringify(value);
  if (json === null) return null;
  return (
    <details className="text-sm text-text-2">
      <summary className="cursor-pointer">Technical details</summary>
      <pre className="mt-2 max-h-64 overflow-auto rounded-md bg-surface-2 p-3 font-mono text-xs text-text">
        {json}
      </pre>
    </details>
  );
}

function stringify(value: unknown): string | null {
  try {
    return JSON.stringify(value, null, 2) ?? null;
  } catch {
    return null;
  }
}

/** What to show when a write has no readable change: one sentence, with the
 * staged payload (when there is one) behind the closed disclosure. */
export function NoReadableChange({ technical }: { technical?: unknown }): React.JSX.Element {
  const hasPayload =
    technical !== undefined &&
    technical !== null &&
    !(typeof technical === "object" && Object.keys(technical as object).length === 0);
  return (
    <section aria-label="What this change does" className="flex flex-col gap-3">
      <p className="m-0 text-sm text-text">This change cannot be shown in words.</p>
      {hasPayload ? <TechnicalDetails value={technical} /> : null}
    </section>
  );
}
