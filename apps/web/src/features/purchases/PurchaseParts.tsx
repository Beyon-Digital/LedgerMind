//! Small shared pieces of the purchase screens: the status badge (an icon and
//! words, never colour alone) and the receipt status line.

import {
  Archive,
  Ban,
  CircleCheck,
  CircleDashed,
  CircleX,
  Clock,
  PackageCheck,
  PackageOpen,
  type LucideIcon,
} from "lucide-react";
import { Badge } from "@finops/ui/primitives";

import { lifecycleView, type StatusIcon } from "./orderModel";
import type { PoLifecycle, ReceiptRow } from "./purchasesApi";

const ICONS: Record<StatusIcon, LucideIcon> = {
  draft: CircleDashed,
  waiting: Clock,
  approved: CircleCheck,
  rejected: CircleX,
  partial: PackageOpen,
  received: PackageCheck,
  closed: Archive,
  cancelled: Ban,
};

export function StatusBadge({ lifecycle }: { lifecycle: PoLifecycle }): React.JSX.Element {
  const view = lifecycleView(lifecycle);
  const Icon = ICONS[view.icon];
  return (
    <Badge tone={view.tone} className="gap-1">
      <Icon aria-hidden="true" className="size-4 stroke-icon" />
      {view.label}
    </Badge>
  );
}

interface ReceiptState {
  label: string;
  tone: "neutral" | "success" | "danger";
  Icon: LucideIcon;
}

/** Where a receipt document stands. Whether its stock lines were put into
 * stock only means something for a posted receipt that has goods on it. */
export function receiptState(receipt: ReceiptRow): ReceiptState {
  if (receipt.lifecycle === "PENDING_TOLERANCE") {
    return { label: "Waiting for a decision on the extra quantity", tone: "neutral", Icon: Clock };
  }
  if (receipt.lifecycle === "REJECTED") {
    return { label: "Rejected", tone: "danger", Icon: CircleX };
  }
  if (receipt.doc_kind === "RETURN") {
    return { label: "Returned to the vendor", tone: "neutral", Icon: PackageOpen };
  }
  if (receipt.goods_line_count === 0) {
    return { label: "Recorded", tone: "neutral", Icon: CircleCheck };
  }
  return receipt.stocked
    ? { label: "In stock", tone: "success", Icon: PackageCheck }
    : { label: "Not put into stock", tone: "neutral", Icon: PackageOpen };
}

export function ReceiptBadge({ receipt }: { receipt: ReceiptRow }): React.JSX.Element {
  const { label, tone, Icon } = receiptState(receipt);
  return (
    <Badge tone={tone} className="gap-1">
      <Icon aria-hidden="true" className="size-4 stroke-icon" />
      {label}
    </Badge>
  );
}

/** What kind of document a receipt row is, in words. */
export function receiptKindLabel(receipt: Pick<ReceiptRow, "doc_kind" | "goods_line_count">) {
  if (receipt.doc_kind === "RETURN") return "Goods returned";
  return receipt.goods_line_count === 0 ? "Service accepted" : "Goods received";
}
