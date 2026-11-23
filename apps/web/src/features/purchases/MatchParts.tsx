//! Small shared pieces of the bill matching screens: the status badges (an icon
//! and words, never colour alone) and the lines of a match with their variances.
//! Quantities and money are exact text from the server; nothing here shows an id.

import { CircleCheck, CircleX, Clock, type LucideIcon } from "lucide-react";
import { Badge } from "@finops/ui/primitives";

import { displayMoney } from "../../lib/finance";
import { priceText } from "./orderModel";
import { serverPercent } from "./matchModel";
import type { MatchLineRow, MatchStatus } from "./matchApi";

interface StatusView {
  label: string;
  tone: "neutral" | "success" | "danger";
  Icon: LucideIcon;
}

const STATUS: Record<MatchStatus, StatusView> = {
  APPLIED: { label: "Matched", tone: "success", Icon: CircleCheck },
  PENDING_TOLERANCE: { label: "Waiting for a decision", tone: "neutral", Icon: Clock },
  REJECTED: { label: "Match rejected", tone: "danger", Icon: CircleX },
};

export function MatchStatusBadge({ status }: { status: MatchStatus }): React.JSX.Element {
  const { label, tone, Icon } = STATUS[status];
  return (
    <Badge tone={tone} className="gap-1">
      <Icon aria-hidden="true" className="size-4 stroke-icon" />
      {label}
    </Badge>
  );
}

export function ToleranceBadge({
  outside,
  className,
}: {
  outside: boolean;
  className?: string;
}): React.JSX.Element {
  return outside ? (
    <Badge tone="neutral" className={`gap-1 ${className ?? ""}`}>
      <Clock aria-hidden="true" className="size-4 stroke-icon" />
      Outside the tolerance
    </Badge>
  ) : (
    <Badge tone="success" className={`gap-1 ${className ?? ""}`}>
      <CircleCheck aria-hidden="true" className="size-4 stroke-icon" />
      Inside the tolerance
    </Badge>
  );
}

function Fact({ label, value }: { label: string; value: string }): React.JSX.Element {
  return (
    <div className="flex items-baseline justify-between gap-3 sm:flex-col sm:items-start sm:justify-start sm:gap-1">
      <dt className="text-xs text-text-3">{label}</dt>
      <dd className="m-0 text-sm tabular-nums text-text wrap-anywhere">{value}</dd>
    </div>
  );
}

/** A signed difference, so that more and less read differently without colour. */
function signed(text: string): string {
  if (text === "0") return "no difference";
  return text.startsWith("-") ? text : `+${text}`;
}

/** The lines of a match: each bill line against the order line it was bound to,
 * what the bill claimed and receipts funded, and how far the price and the
 * quantity are from the order, with the verdict against the tolerance. */
export function MatchLines({ lines }: { lines: readonly MatchLineRow[] }): React.JSX.Element {
  return (
    <ul aria-label="Matched lines" className="m-0 flex list-none flex-col p-0">
      {lines.map((line) => (
        <li
          key={line.match_line_id}
          className="flex flex-col gap-3 border-b border-border py-3 first:pt-0"
        >
          <div className="flex flex-wrap items-start justify-between gap-2">
            <div className="flex min-w-0 flex-col gap-1">
              <span className="text-sm font-medium text-text">
                {line.bill_description ?? "Bill line"}
              </span>
              <span className="text-xs text-text-3">
                {`Matched to ${line.po_ref ? `order ${line.po_ref}` : "the order"}, line ${line.po_line_seq}: ${line.po_description}`}
                {line.mode === "THREE_WAY" ? " · three-way, with receipt lines" : " · two-way"}
              </span>
            </div>
            <ToleranceBadge outside={line.tolerance_state === "BREACH"} />
          </div>
          <dl className="m-0 grid grid-cols-1 gap-2 sm:grid-cols-4">
            <Fact label="Billed" value={line.declared_qty} />
            <Fact label="Funded by receipts" value={line.billed_qty} />
            <Fact label="Unit price on the order" value={priceText(line.po_unit_price)} />
            <Fact label="Unit price on the bill" value={priceText(line.bill_unit_price)} />
            <Fact
              label="Price difference"
              value={`${signed(line.price_variance)} (${serverPercent(line.price_variance_pct)})`}
            />
            <Fact
              label="Quantity not funded"
              value={`${line.qty_variance} (${serverPercent(line.qty_variance_pct)})`}
            />
            <Fact label="At the order's price" value={displayMoney(line.po_basis_amount)} />
            <Fact label="At the bill's price" value={displayMoney(line.bill_basis_amount)} />
          </dl>
        </li>
      ))}
    </ul>
  );
}
