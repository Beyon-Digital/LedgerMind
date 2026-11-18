/**
 * The readable form of a staged AI write (Phase 2b): what changes, for whom,
 * how much, and how to undo it. The server builds this from the staged payload
 * and its facts; the card shows it instead of raw JSON. Technical details stay
 * behind a disclosure.
 */
import * as React from "react";

export interface ReadablePreviewLine {
  description?: string;
  quantity?: string;
  unit_price?: string;
  discount_percent?: string | null;
  tax_code?: string | null;
}

export interface ReadablePreviewData {
  headline: string;
  amount?: string | null;
  currency?: string | null;
  net?: string | null;
  tax?: string | null;
  memo?: string | null;
  reason?: string | null;
  lines?: ReadablePreviewLine[];
  effect?: string | null;
  undo?: string | null;
  posts?: boolean;
}

function str(v: unknown): string | null {
  return typeof v === "string" && v.trim() ? v : null;
}

/** Parse an untrusted preview; `null` when it is not a readable preview. */
export function readablePreview(raw: unknown): ReadablePreviewData | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const o = raw as Record<string, unknown>;
  const headline = str(o.headline);
  if (!headline) return null;
  const lines = Array.isArray(o.lines)
    ? o.lines
        .filter((l): l is Record<string, unknown> => !!l && typeof l === "object")
        .map((l) => ({
          description: str(l.description) ?? undefined,
          quantity: str(l.quantity) ?? undefined,
          unit_price: str(l.unit_price) ?? undefined,
          discount_percent: str(l.discount_percent),
          tax_code: str(l.tax_code),
        }))
    : undefined;
  return {
    headline,
    amount: str(o.amount),
    currency: str(o.currency),
    net: str(o.net),
    tax: str(o.tax),
    memo: str(o.memo),
    reason: str(o.reason),
    lines,
    effect: str(o.effect),
    undo: str(o.undo),
    posts: o.posts === true,
  };
}

function Money({ value, currency }: { value: string; currency?: string | null }) {
  return (
    <span className="tabular-nums">
      {value}
      {currency ? ` ${currency}` : ""}
    </span>
  );
}

export function ReadablePreview({
  preview,
  technical,
}: {
  preview: ReadablePreviewData;
  /** The staged payload, shown only on request. */
  technical?: unknown;
}): React.JSX.Element {
  const assistantText = preview.reason ?? preview.memo;
  return (
    <section aria-label="What this change does" className="flex flex-col gap-4">
      <h3 className="m-0 text-xl font-semibold text-text">{preview.headline}</h3>

      {preview.amount ? (
        <dl className="grid grid-cols-2 gap-x-4 gap-y-2 text-sm sm:max-w-reading">
          {preview.net ? (
            <>
              <dt className="text-text-2">Before tax</dt>
              <dd className="m-0 text-right text-text">
                <Money value={preview.net} currency={preview.currency} />
              </dd>
            </>
          ) : null}
          {preview.tax ? (
            <>
              <dt className="text-text-2">Tax</dt>
              <dd className="m-0 text-right text-text">
                <Money value={preview.tax} currency={preview.currency} />
              </dd>
            </>
          ) : null}
          <dt className="font-medium text-text">Total</dt>
          <dd className="m-0 text-right font-medium text-text">
            <Money value={preview.amount} currency={preview.currency} />
          </dd>
        </dl>
      ) : null}

      {preview.lines && preview.lines.length > 0 ? (
        <table className="w-full border-collapse text-sm">
          <caption className="sr-only">Lines</caption>
          <thead>
            <tr className="border-b border-border text-left text-text-2">
              <th scope="col" className="py-2 font-medium">
                Description
              </th>
              <th scope="col" className="py-2 text-right font-medium">
                Quantity
              </th>
              <th scope="col" className="py-2 text-right font-medium">
                Unit price
              </th>
            </tr>
          </thead>
          <tbody>
            {preview.lines.map((line, i) => (
              <tr key={i} className="border-b border-border text-text">
                <td className="py-2">
                  {line.description}
                  {line.tax_code ? (
                    <span className="block text-xs text-text-3">Tax code {line.tax_code}</span>
                  ) : null}
                  {line.discount_percent ? (
                    <span className="block text-xs text-text-3">
                      {line.discount_percent}% discount
                    </span>
                  ) : null}
                </td>
                <td className="py-2 text-right tabular-nums">{line.quantity}</td>
                <td className="py-2 text-right tabular-nums">{line.unit_price}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : null}

      {assistantText ? (
        <div className="flex flex-col gap-1">
          <p className="m-0 text-xs text-text-3">
            {preview.reason ? "Reason" : "Note"} written by the assistant, not verified
          </p>
          <p className="m-0 text-sm text-text">{assistantText}</p>
        </div>
      ) : null}

      <div className="flex flex-col gap-1 text-sm">
        {preview.effect ? <p className="m-0 text-text">{preview.effect}</p> : null}
        {preview.undo ? <p className="m-0 text-text-2">{preview.undo}</p> : null}
      </div>

      {technical !== undefined && technical !== null ? (
        <details className="text-sm text-text-2">
          <summary className="cursor-pointer">Show technical details</summary>
          <pre className="mt-2 max-h-64 overflow-auto rounded-md bg-surface-2 p-3 font-mono text-xs text-text">
            {JSON.stringify(technical, null, 2)}
          </pre>
        </details>
      ) : null}
    </section>
  );
}
