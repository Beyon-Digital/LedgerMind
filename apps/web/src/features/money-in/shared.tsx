//! Shared building blocks for the money-in lane (web): the action bar, exact
//! money display, record facts, document lines and party names.

import { formatAmount } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import {
  Badge,
  Button,
  InlineError,
  SectionTitle,
  Skeleton,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@finops/ui/primitives";

import type { CommercialContact, DocumentLine } from "./api";

/** The width and rhythm every money-in screen shares. */
export const PAGE = "mx-auto flex w-full max-w-app flex-col gap-4";

/** The actions that end a form or a review, kept in reach at the bottom. */
export function DecisionBar({
  note,
  children,
}: {
  /** What pressing the main button does, where its words do not say it all. */
  note?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <div className="sticky bottom-0 z-10 flex flex-wrap items-center justify-end gap-2 border-t border-border bg-bg py-3">
      {note ? <span className="mr-auto text-sm text-text-2">{note}</span> : null}
      {children}
    </div>
  );
}

const MONEY_SIZES = {
  body: "",
  bodyMedium: "font-medium",
  heading: "text-lg font-semibold",
  title: "text-2xl font-semibold",
} as const;

/** An amount off the wire in its currency, exactly; a dash when there is none. */
export function Money({
  amount,
  currency,
  variant = "bodyMedium",
}: {
  amount: string | null | undefined;
  currency?: string | null;
  variant?: keyof typeof MONEY_SIZES;
}): React.JSX.Element {
  if (!amount) return <span className="text-text-3">—</span>;
  return (
    <span className={`whitespace-nowrap tabular-nums ${MONEY_SIZES[variant]}`}>
      {formatAmount(amount, currency)}
    </span>
  );
}

export type Fact = [label: string, value: React.ReactNode];

/** What a record says about itself, label over value. Each takes the width it
 * needs, so a long amount moves to the next row and never over its neighbour. */
export function Facts({
  items,
}: {
  /** A fact that does not apply is left out by passing nothing for it. */
  items: ReadonlyArray<Fact | null | false | undefined | "">;
}): React.JSX.Element {
  return (
    <dl className="m-0 flex flex-wrap gap-x-8 gap-y-3">
      {items
        .filter((item): item is Fact => Boolean(item))
        .map(([label, value]) => (
          <div key={label} className="min-w-16 max-w-full">
            <dt className="text-xs text-text-3">{label}</dt>
            <dd className="m-0 break-words text-sm text-text">{value}</dd>
          </div>
        ))}
    </dl>
  );
}

/** A document's lines. A phone has no room for the columns, so the quantity and
 * the price go under the description there. */
export function DocumentLines({
  lines,
  currency,
  loading,
  error,
  onRetry,
  amountOf = (line) => line.gross_amount,
  tax = false,
}: {
  lines: readonly DocumentLine[];
  currency: string;
  loading: boolean;
  error?: string | null;
  onRetry?: () => void;
  /** The line's total: a draft's comes from the server's preview. */
  amountOf?: (line: DocumentLine) => string | null | undefined;
  /** Show the net and tax columns too. */
  tax?: boolean;
}): React.JSX.Element {
  if (error) return <LoadFailed what="the lines" error={error} onRetry={onRetry} />;
  if (loading) {
    return (
      <div role="status" aria-label="Loading lines" className="flex flex-col gap-2">
        <Skeleton className="h-10 w-full" />
        <Skeleton className="h-10 w-full" />
        <Skeleton className="h-10 w-full" />
      </div>
    );
  }
  const wide = "hidden sm:table-cell";
  return (
    <Table aria-label="Lines">
      <TableHeader>
        <TableRow>
          <TableHead>Description</TableHead>
          <TableHead numeric className={wide}>
            Quantity
          </TableHead>
          <TableHead numeric className={wide}>
            Unit price
          </TableHead>
          {tax ? (
            <>
              <TableHead numeric className={wide}>
                Net
              </TableHead>
              <TableHead numeric className={wide}>
                Tax
              </TableHead>
            </>
          ) : null}
          <TableHead numeric>Amount</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {lines.map((line) => (
          <TableRow key={line.line_id}>
            <TableCell>
              <span className="block break-words">{line.description}</span>
              <span className="block text-xs text-text-3 sm:hidden">
                {`${line.quantity} × ${formatAmount(line.unit_price, currency)}`}
              </span>
            </TableCell>
            <TableCell numeric className={wide}>
              {line.quantity}
            </TableCell>
            <TableCell numeric className={wide}>
              <Money amount={line.unit_price} currency={currency} variant="body" />
            </TableCell>
            {tax ? (
              <>
                <TableCell numeric className={wide}>
                  <Money amount={line.net_amount} currency={currency} variant="body" />
                </TableCell>
                <TableCell numeric className={wide}>
                  <Money amount={line.tax_amount} currency={currency} variant="body" />
                </TableCell>
              </>
            ) : null}
            <TableCell numeric>
              <Money amount={amountOf(line)} currency={currency} variant="body" />
            </TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

/** Something this screen needs could not be read. */
export function LoadFailed({
  what,
  error,
  onRetry,
}: {
  what: string;
  error: string;
  onRetry?: () => void;
}): React.JSX.Element {
  return (
    <InlineError
      message={`Couldn’t load ${what}. ${error}`}
      action={
        onRetry ? (
          <Button size="compact" onClick={onRetry}>
            Try again
          </Button>
        ) : undefined
      }
    />
  );
}

/** Layout-matched loading state: a heading row and a few content blocks. */
export function LaneLoading({ label = "Loading" }: { label?: string }): React.JSX.Element {
  return (
    <div role="status" aria-label={label} className="flex flex-col gap-4 py-4">
      <Skeleton className="h-6 w-48" />
      <Skeleton className="h-24 w-full" />
      <Skeleton className="h-24 w-full" />
    </div>
  );
}

/** party_id → display name via the contacts list (v2 parties surface there
 * with their role); falls back to a short id so a name-less party still
 * renders honestly. */
export function partyName(
  contacts: CommercialContact[] | undefined,
  partyId: string | null | undefined,
): string {
  if (!partyId) return "—";
  const found = contacts?.find((c) => c.party_id === partyId || c.id === partyId);
  return found?.name ?? `Party ${partyId.slice(0, 8)}`;
}

/** Two letters for a person or company, or nothing when there is no name. */
export function initialsOf(name: string | null | undefined): string | undefined {
  const words = (name ?? "").split(/\s+/).filter((word) => /^[\p{L}\p{N}]/u.test(word));
  const [first, second] = words;
  if (!first) return undefined;
  return (second ? `${first.charAt(0)}${second.charAt(0)}` : first.slice(0, 2)).toUpperCase();
}

/** A titled card: a section of a record, found by its picture. */
export function SectionCard({
  icon,
  title,
  subtitle,
  children,
}: {
  icon: IconName;
  title: string;
  subtitle?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <section className="min-w-0 rounded-card border border-border bg-surface p-4">
      <SectionTitle icon={icon} className="mb-3">
        {title}
      </SectionTitle>
      {subtitle ? <p className="m-0 mb-3 text-sm text-text-2">{subtitle}</p> : null}
      {children}
    </section>
  );
}

/** A document's or a payment's state. The words say it; the colour only helps. */
export function StatusPill({
  label,
  tone,
}: {
  label: string;
  tone: "accent" | "neutral" | "success" | "warning" | "danger" | "info";
}): React.JSX.Element {
  return <Badge tone={tone === "success" || tone === "danger" ? tone : "neutral"}>{label}</Badge>;
}
