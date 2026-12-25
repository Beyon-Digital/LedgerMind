//! Said before money is recorded without a bill: nothing on it can be checked
//! for a credit, so any GST in it becomes cost. A bill names the item and can
//! claim it.

import { CircleAlert } from "@finops/ui/icons";
import { Button } from "@finops/ui/primitives";

import { useIndia } from "./useIndia";

export function GstToCostNotice({
  taxed,
  disabled,
  onBill,
}: {
  /** A tax code is chosen. Rules from before credit was checked claim its GST. */
  taxed: boolean;
  disabled?: boolean;
  onBill?: () => void;
}): React.JSX.Element | null {
  const { gst, checksCredit } = useIndia();
  if (!gst || (taxed && !checksCredit)) return null;
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 border-y border-border py-3">
      <p className="flex items-center gap-2 text-sm text-text">
        <CircleAlert aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
        <span>Any GST in this goes to cost, not credit.</span>
      </p>
      {onBill ? (
        <Button size="compact" disabled={disabled} onClick={onBill}>
          Enter as a bill
        </Button>
      ) : null}
    </div>
  );
}
