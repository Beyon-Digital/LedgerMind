//! The workspace's name on the brand's colour, at the top of the sidebar and of
//! the phone's Menu (ADR-0017). Pressing it switches workspace.

import { ChevronsUpDown } from "@finops/ui/icons";

import { isLocalRuntime } from "../lib/runtime-config";

export function WorkspaceCard({
  label,
  onClick,
}: {
  label: string;
  onClick: () => void;
}): React.JSX.Element {
  return (
    <button
      type="button"
      data-slot="workspace-card"
      aria-label="Switch workspace"
      onClick={onClick}
      className="bg-area-today area-shaded flex w-full shrink-0 items-center gap-2 rounded-tile border-0 p-2 text-left text-on-area"
    >
      <span
        aria-hidden="true"
        className="inline-flex size-8 shrink-0 items-center justify-center rounded-full bg-on-area-soft text-base font-semibold"
      >
        {label.slice(0, 1).toUpperCase()}
      </span>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm font-semibold">{label}</span>
        <span className="truncate text-xs">
          {isLocalRuntime() ? "On this device" : "Switch workspace"}
        </span>
      </span>
      <ChevronsUpDown aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
    </button>
  );
}
