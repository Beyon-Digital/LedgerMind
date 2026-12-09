//! A stock movement's kind: which way the stock went, as a picture beside the
//! words.

import type { IconName } from "@finops/icons";
import { IconChip } from "@finops/ui/primitives";

import { titleCase } from "../workbench/helpers";

const ICONS: Record<string, IconName> = {
  RECEIPT: "inbox",
  ISSUE: "send",
  RETURN_RECEIPT: "back",
  RETURN_ISSUE: "back",
  VENDOR_RETURN: "back",
  TRANSFER_OUT: "arrow",
  TRANSFER_IN: "down",
  ADJUST: "tool",
};

export function MovementKind({ kind }: { kind: string }): React.JSX.Element {
  return (
    <span className="flex items-center gap-2">
      <IconChip icon={ICONS[kind] ?? "package"} size="sm" />
      {titleCase(kind)}
    </span>
  );
}
