//! The proposal at a glance, in the chat: which accounts or items, and how much.
//! The proposal screen shows the whole change.

import { formatMoney, type ReadableView } from "@finops/api-client";

/** Rows shown in the chat; the rest are one tap away. */
const ROWS = 4;

export function ProposalSummary({ view }: { view: ReadableView }): React.JSX.Element | null {
  const rows =
    view.accounts?.kind === "touched"
      ? view.accounts.lines.map((line) => {
          const credit = /^[0.,]*$/.test(line.debit);
          return {
            what: `${line.number} ${line.name}`,
            value: credit
              ? `Credit ${formatMoney(line.credit, view.currency)}`
              : `Debit ${formatMoney(line.debit, view.currency)}`,
          };
        })
      : view.changes.map((change) => ({ what: change.subject, value: change.after ?? "" }));
  const note = view.model_text[0];
  if (rows.length === 0 && !note) return null;
  return (
    <div className="flex flex-col gap-2 text-sm">
      {rows.length > 0 ? (
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {rows.slice(0, ROWS).map((row, index) => (
            <li key={index} className="flex flex-wrap justify-between gap-x-3">
              <span className="min-w-0 break-words text-text">{row.what}</span>
              <span className="whitespace-nowrap tabular-nums text-text-2">{row.value}</span>
            </li>
          ))}
          {rows.length > ROWS ? (
            <li className="text-text-2">{`and ${rows.length - ROWS} more`}</li>
          ) : null}
        </ul>
      ) : null}
      {note ? (
        <p className="m-0 line-clamp-2 text-text-2">
          <span className="lm-sr-only">{`${note.label} written by Copilot: `}</span>
          {`“${note.text}”`}
        </p>
      ) : null}
    </div>
  );
}
