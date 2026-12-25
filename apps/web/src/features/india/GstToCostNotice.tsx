//! Said before money is recorded with nobody it was paid to: no bill is made, so
//! any GST in it becomes cost.

import { CircleAlert } from "@finops/ui/icons";

import { useIndia } from "./useIndia";

export function GstToCostNotice(): React.JSX.Element | null {
  const { gst } = useIndia();
  if (!gst) return null;
  return (
    <p className="flex items-center gap-2 border-y border-border py-3 text-sm text-text">
      <CircleAlert aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
      <span>Any GST in this goes to cost. To claim it, choose the vendor and a tax code.</span>
    </p>
  );
}
