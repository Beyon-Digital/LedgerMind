//! What a prepared return says, part by part: its problems, its tables, the
//! credit and the tax to pay, and how it agrees with the ledger. Every figure is
//! the server's own text.

import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import {
  formatAmount,
  type GstCredit,
  type GstException,
  type GstHeads,
  type GstInterstateRow,
  type GstLiability,
  type GstPreparedReturn,
  type GstTableTotal,
  type GstTieOut,
} from "@finops/api-client";
import { CircleCheck, Info, TriangleAlert } from "@finops/ui/icons";
import {
  Button,
  Disclosure,
  SectionTitle,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@finops/ui/primitives";

import { useViewport } from "../../app/viewport";
import { navigate } from "../../lib/router";
import { counted } from "../setup/parts";
import { documentScreen, gstMessage, HEADS, noTax, TIE_OUT_WORDS } from "./api";

export const money = (amount: string): string => formatAmount(amount, "INR");
export const LIST = "m-0 flex list-none flex-col border-t border-border p-0";

export interface HeadsRow {
  label: string;
  heads: GstHeads;
  /** Under the label, in smaller type. */
  note?: string;
  strong?: boolean;
}

/** The three heads under a row's name, where a phone has no room for a column
 * each. A long amount moves down whole: a figure is never broken in two. */
function HeadsLine({ heads, strong }: { heads: GstHeads; strong?: boolean }): React.JSX.Element {
  return (
    <span className="flex flex-wrap gap-x-4 gap-y-1 text-sm">
      {HEADS.map((head) => (
        <span key={head.key} className="flex flex-1 flex-col">
          <span className="text-xs text-text-3">{head.label}</span>
          <span
            className={`whitespace-nowrap tabular-nums text-text ${strong ? "font-semibold" : "font-medium"}`}
          >
            {money(heads[head.key])}
          </span>
        </span>
      ))}
    </span>
  );
}

/** Rows of tax by head. */
export function HeadsTable({
  label,
  rows,
}: {
  label: string;
  rows: readonly HeadsRow[];
}): React.JSX.Element {
  const { compact } = useViewport();
  if (compact)
    return (
      <ul aria-label={label} className={LIST}>
        {rows.map((row, index) => (
          <li
            key={`${row.label}:${index}`}
            className="flex flex-col gap-1 border-b border-border py-3"
          >
            <span className={`text-sm text-text ${row.strong ? "font-semibold" : ""}`}>
              {row.label}
            </span>
            {row.note ? <span className="text-xs text-text-3">{row.note}</span> : null}
            <HeadsLine heads={row.heads} strong={row.strong} />
          </li>
        ))}
      </ul>
    );
  return (
    <Table aria-label={label}>
      <TableHeader>
        <TableRow>
          <TableHead>
            <span className="sr-only">Row</span>
          </TableHead>
          {HEADS.map((head) => (
            <TableHead key={head.key} numeric>
              {head.label}
            </TableHead>
          ))}
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((row, index) => (
          <TableRow key={`${row.label}:${index}`}>
            <TableCell className={row.strong ? "font-semibold" : undefined}>
              <span className="block">{row.label}</span>
              {row.note ? <span className="block text-xs text-text-3">{row.note}</span> : null}
            </TableCell>
            {HEADS.map((head) => (
              <TableCell
                key={head.key}
                numeric
                className={row.strong ? "font-semibold" : undefined}
              >
                {money(row.heads[head.key])}
              </TableCell>
            ))}
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

/** Opens a document by its id: where it lives depends on what it is. */
export function OpenDocument({
  headerId,
  name,
}: {
  headerId: string;
  name: string;
}): React.JSX.Element {
  const open = useMutation({
    mutationFn: () => documentScreen(headerId),
    onSuccess: (href) => navigate(href),
  });
  return (
    <span className="flex shrink-0 flex-col items-end gap-1">
      <Button
        size="compact"
        pending={open.isPending}
        aria-label={`Open ${name}`}
        onClick={() => open.mutate()}
      >
        Open
      </Button>
      {open.isError ? (
        <span role="alert" className="text-xs text-danger">
          {gstMessage(open.error)}
        </span>
      ) : null}
    </span>
  );
}

function ExceptionRow({ entry }: { entry: GstException }): React.JSX.Element {
  const blocking = entry.severity === "BLOCKING";
  const Icon = blocking ? TriangleAlert : Info;
  return (
    <li className="flex items-start gap-3 border-b border-border py-3">
      <Icon
        aria-hidden="true"
        className={`mt-px size-5 shrink-0 stroke-icon ${blocking ? "text-danger" : "text-text-3"}`}
      />
      <span className="flex min-w-0 flex-1 flex-col gap-px">
        {entry.reference ? (
          <span className="break-words text-sm font-medium text-text">{entry.reference}</span>
        ) : null}
        <span className="break-words text-sm text-text-2">{entry.message}</span>
      </span>
      {entry.header_id ? (
        <OpenDocument headerId={entry.header_id} name={entry.reference ?? "the document"} />
      ) : null}
    </li>
  );
}

/** What stops the return, then what is worth knowing. */
export function Exceptions({
  detail,
}: {
  detail: Pick<GstPreparedReturn, "exceptions" | "exception_counts">;
}): React.JSX.Element | null {
  const blocking = detail.exceptions.filter((entry) => entry.severity === "BLOCKING");
  const warnings = detail.exceptions.filter((entry) => entry.severity === "WARNING");
  const { blocking: stops, warnings: notes } = detail.exception_counts;
  if (stops + notes === 0) return null;
  const row = (entry: GstException, index: number) => (
    <ExceptionRow key={`${entry.code}:${entry.header_id ?? ""}:${index}`} entry={entry} />
  );
  return (
    <section aria-label="Problems" className="flex flex-col gap-3">
      {stops > 0 ? (
        <>
          <SectionTitle icon="warning">{`To resolve · ${stops}`}</SectionTitle>
          <ul aria-label="To resolve" className={LIST}>
            {blocking.map(row)}
          </ul>
        </>
      ) : null}
      {notes > 0 ? (
        <Disclosure summary={`Worth knowing · ${notes}`} defaultOpen={notes <= 5}>
          <ul aria-label="Worth knowing" className={LIST}>
            {warnings.map(row)}
          </ul>
        </Disclosure>
      ) : null}
    </section>
  );
}

/** The tables of the portal, one row each. */
export function TotalsTable({
  label,
  rows,
}: {
  label: string;
  rows: readonly GstTableTotal[];
}): React.JSX.Element {
  const { compact } = useViewport();
  if (rows.length === 0) return <p className="text-base text-text-2">Nothing to report.</p>;
  if (compact)
    return (
      <ul aria-label={label} className={LIST}>
        {rows.map((row) => (
          <li key={row.code} className="flex flex-col gap-1 border-b border-border py-3">
            <span className="text-sm font-medium text-text">{row.label}</span>
            <span className="text-xs text-text-3">
              {row.code} · {counted(row.records, "record")}
            </span>
            <span className="flex flex-wrap justify-between gap-2 text-sm">
              <span className="text-text-2">Taxable</span>
              <span className="font-medium tabular-nums text-text">{money(row.taxable)}</span>
            </span>
            <HeadsLine heads={row.tax} />
          </li>
        ))}
      </ul>
    );
  return (
    <Table aria-label={label}>
      <TableHeader>
        <TableRow>
          <TableHead>Table</TableHead>
          <TableHead numeric>Records</TableHead>
          <TableHead numeric>Taxable</TableHead>
          {HEADS.map((head) => (
            <TableHead key={head.key} numeric>
              {head.label}
            </TableHead>
          ))}
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((row) => (
          <TableRow key={row.code}>
            <TableCell>
              <span className="block font-medium">{row.label}</span>
              <span className="block text-xs text-text-3">{row.code}</span>
            </TableCell>
            <TableCell numeric>{row.records}</TableCell>
            <TableCell numeric>{money(row.taxable)}</TableCell>
            {HEADS.map((head) => (
              <TableCell key={head.key} numeric>
                {money(row.tax[head.key])}
              </TableCell>
            ))}
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

const OPENING_WORDS: Record<GstLiability["opening_source"], string> = {
  CARRIED: "Carried from the last payment",
  RECORDED: "The balance you recorded",
  SMALLER: "The smaller of what was carried and what you recorded",
  UNKNOWN: "Not recorded, so taken as zero",
};

export function CreditPanel({ credit }: { credit: GstCredit }): React.JSX.Element {
  const rows: HeadsRow[] = [
    { label: "On purchases", heads: credit.other },
    { label: "On imported services", heads: credit.import_of_services },
    { label: "On reverse charge", heads: credit.reverse_charge },
    { label: "Taken back by credit notes", heads: credit.notes },
    { label: "Blocked by law", heads: credit.blocked },
    { label: "Given back on cancelled bills", heads: credit.reversed },
  ];
  const shown = rows.filter((row, index) => index === 0 || !noTax(row.heads));
  return (
    <section aria-labelledby="gst-credit" className="flex flex-col gap-3">
      <SectionTitle icon="money-in" id="gst-credit">
        Input credit
      </SectionTitle>
      <HeadsTable label="Input credit" rows={shown} />
    </section>
  );
}

export function LiabilityPanel({ liability }: { liability: GstLiability }): React.JSX.Element {
  const used: HeadsRow[] = [
    { label: "Paid from IGST credit", heads: liability.set_off.from_igst },
    { label: "Paid from CGST credit", heads: liability.set_off.from_cgst },
    { label: "Paid from SGST credit", heads: liability.set_off.from_sgst },
  ].filter((row) => !noTax(row.heads));
  return (
    <section aria-labelledby="gst-pay" className="flex flex-col gap-3">
      <SectionTitle icon="money-out" id="gst-pay">
        Tax to pay
      </SectionTitle>
      <HeadsTable
        label="Tax to pay"
        rows={[
          { label: "Tax on sales", heads: liability.output_tax },
          ...used,
          ...(noTax(liability.reverse_charge)
            ? []
            : [
                {
                  label: "Reverse charge",
                  heads: liability.reverse_charge,
                  note: "Always paid in cash",
                },
              ]),
          { label: "To pay in cash", heads: liability.cash, strong: true },
        ]}
      />
      <Disclosure summary="Credit balance">
        <HeadsTable
          label="Credit balance"
          rows={[
            {
              label: "At the start",
              heads: liability.opening_credit,
              note: OPENING_WORDS[liability.opening_source],
            },
            { label: "Added by this return", heads: liability.net_credit },
            { label: "Left for the next return", heads: liability.closing_credit, strong: true },
          ]}
        />
      </Disclosure>
    </section>
  );
}

export function InterstatePanel({
  rows,
}: {
  rows: readonly GstInterstateRow[];
}): React.JSX.Element | null {
  if (rows.length === 0) return null;
  return (
    <Disclosure summary={`Table 3.2, sales to other states · ${rows.length}`}>
      <Table aria-label="Sales to other states">
        <TableHeader>
          <TableRow>
            <TableHead>Customers</TableHead>
            <TableHead>Place of supply</TableHead>
            <TableHead numeric>Taxable</TableHead>
            <TableHead numeric>IGST</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((row) => (
            <TableRow key={`${row.customer}:${row.place_of_supply}`}>
              <TableCell>
                {row.customer === "COMPOSITION" ? "Composition" : "Not registered"}
              </TableCell>
              <TableCell>{row.place_of_supply}</TableCell>
              <TableCell numeric>{money(row.taxable)}</TableCell>
              <TableCell numeric>{money(row.igst)}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </Disclosure>
  );
}

/** Whether the ledger says the same as the return, and what makes the
 * difference when it does not. */
export function TieOutPanel({ tieOut }: { tieOut: GstTieOut }): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const Icon = tieOut.holds ? CircleCheck : TriangleAlert;
  return (
    <section aria-labelledby="gst-tie-out" className="flex flex-col gap-3">
      <SectionTitle
        icon="accounting"
        id="gst-tie-out"
        aside={
          <Button
            variant="ghost"
            size="compact"
            aria-expanded={open}
            onClick={() => setOpen((shown) => !shown)}
          >
            {open ? "Hide figures" : "Show figures"}
          </Button>
        }
      >
        Agreement with the ledger
      </SectionTitle>
      <p className="flex items-center gap-2 text-sm text-text">
        <Icon
          aria-hidden="true"
          className={`size-5 shrink-0 stroke-icon ${tieOut.holds ? "text-success" : "text-danger"}`}
        />
        {tieOut.holds
          ? "The return and the ledger agree."
          : "The return and the ledger do not agree."}
      </p>
      {open ? (
        <>
          {tieOut.sides.map((side) => (
            <div key={side.side} className="flex flex-col gap-2">
              <h3 className="m-0 text-sm font-medium text-text">
                {side.side === "OUTPUT" ? "Tax on sales" : "Tax on purchases"}
              </h3>
              <HeadsTable
                label={side.side === "OUTPUT" ? "Tax on sales" : "Tax on purchases"}
                rows={[
                  { label: "In the return", heads: side.reported },
                  { label: "Named below", heads: side.named_items },
                  { label: "In the ledger", heads: side.ledger, strong: true },
                ]}
              />
            </div>
          ))}
          {tieOut.items.length > 0 ? (
            <HeadsTable
              label="What makes the difference"
              rows={tieOut.items.map((item, index) => ({
                label: item.reference ?? `Item ${index + 1}`,
                note: TIE_OUT_WORDS[item.reason],
                heads: item.amount,
              }))}
            />
          ) : null}
        </>
      ) : null}
    </section>
  );
}

const KIND_WORDS = {
  INVOICE: "Invoice",
  CREDIT_NOTE: "Credit note",
  BILL: "Bill",
  DEBIT_NOTE: "Vendor credit",
} as const;

export function DocumentsPanel({
  detail,
  more,
}: {
  detail: Pick<GstPreparedReturn, "documents" | "document_count" | "hsn" | "series">;
  more?: React.ReactNode;
}): React.JSX.Element {
  return (
    <section aria-label="Behind the figures" className="flex flex-col gap-2">
      <Disclosure summary={`Documents · ${detail.document_count}`}>
        {detail.documents.length === 0 ? (
          <p className="text-base text-text-2">No documents in this period.</p>
        ) : (
          <ul aria-label="Documents" className={LIST}>
            {detail.documents.map((entry) => (
              <li
                key={entry.header_id}
                className="flex items-center gap-3 border-b border-border py-3"
              >
                <span className="flex min-w-0 flex-1 flex-col gap-px">
                  <span className="break-words text-sm font-medium text-text">{entry.party}</span>
                  <span className="break-words text-xs text-text-2">
                    {[KIND_WORDS[entry.kind], entry.number, entry.gstin]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                </span>
                <span className="shrink-0 text-sm font-medium tabular-nums text-text">
                  {money(entry.invoice_value)}
                </span>
                <OpenDocument headerId={entry.header_id} name={entry.number} />
              </li>
            ))}
          </ul>
        )}
        {more}
      </Disclosure>
      {detail.hsn.length > 0 ? (
        <Disclosure summary={`HSN and SAC · ${detail.hsn.length}`}>
          <Table aria-label="HSN and SAC">
            <TableHeader>
              <TableRow>
                <TableHead>Code</TableHead>
                <TableHead>Sold to</TableHead>
                <TableHead numeric>Rate</TableHead>
                <TableHead numeric>Quantity</TableHead>
                <TableHead numeric>Taxable</TableHead>
                {HEADS.map((head) => (
                  <TableHead key={head.key} numeric>
                    {head.label}
                  </TableHead>
                ))}
              </TableRow>
            </TableHeader>
            <TableBody>
              {detail.hsn.map((row) => (
                <TableRow key={`${row.b2b}:${row.hsn}:${row.rate}:${row.uqc}`}>
                  <TableCell>{row.hsn}</TableCell>
                  <TableCell>{row.b2b ? "Businesses" : "Consumers"}</TableCell>
                  <TableCell numeric>{row.rate}%</TableCell>
                  <TableCell numeric>
                    {row.quantity} {row.uqc}
                  </TableCell>
                  <TableCell numeric>{money(row.taxable)}</TableCell>
                  {HEADS.map((head) => (
                    <TableCell key={head.key} numeric>
                      {money(row.tax[head.key])}
                    </TableCell>
                  ))}
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Disclosure>
      ) : null}
      {detail.series.length > 0 ? (
        <Disclosure summary={`Document numbers · ${detail.series.length}`}>
          <Table aria-label="Document numbers">
            <TableHeader>
              <TableRow>
                <TableHead>Kind</TableHead>
                <TableHead>From</TableHead>
                <TableHead>To</TableHead>
                <TableHead numeric>Total</TableHead>
                <TableHead numeric>Cancelled</TableHead>
                <TableHead numeric>Issued</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {detail.series.map((row) => (
                <TableRow key={`${row.kind}:${row.from}`}>
                  <TableCell>{KIND_WORDS[row.kind]}</TableCell>
                  <TableCell>{row.from}</TableCell>
                  <TableCell>{row.to}</TableCell>
                  <TableCell numeric>{row.total}</TableCell>
                  <TableCell numeric>{row.cancelled}</TableCell>
                  <TableCell numeric>{row.net}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Disclosure>
      ) : null}
    </section>
  );
}

/** Rows the portal's file cannot hold. */
export function FileRefusals({
  rows,
}: {
  rows: GstPreparedReturn["file_refusals"];
}): React.JSX.Element | null {
  if (rows.length === 0) return null;
  return (
    <section aria-labelledby="gst-file" className="flex flex-col gap-3">
      <SectionTitle icon="file" id="gst-file">
        Not possible in the file
      </SectionTitle>
      <ul aria-label="Not possible in the file" className={LIST}>
        {rows.map((row, index) => (
          <li
            key={`${row.reference}:${index}`}
            className="flex flex-col gap-px border-b border-border py-3 text-sm"
          >
            <span className="break-words font-medium text-text">{row.reference}</span>
            <span className="break-words text-text-2">{row.reason}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}
