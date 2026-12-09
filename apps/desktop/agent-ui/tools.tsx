// How each machine tool and picked folder looks, wherever it appears.

import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";
import { AreaTile } from "@finops/ui/primitives";

const TILES: Record<string, [IconName, AreaName]> = {
  machine_list_files: ["documents", "reports"],
  machine_read_file: ["document", "reports"],
  machine_write_file: ["file", "reports"],
  machine_run_command: ["tool", "settings"],
  machine_browser_open: ["link", "banking"],
  machine_browser_snapshot: ["link", "banking"],
  machine_browser_click: ["link", "banking"],
  machine_browser_fill: ["link", "banking"],
  machine_browser_press: ["link", "banking"],
  machine_computer: ["image", "purchases"],
  machine_draft_schedule: ["calendar", "today"],
  machine_preview_import: ["users", "contacts"],
};

/** The tool's tile: its colour says the kind of action before the words do. */
export function ToolTile({ tool }: { tool: string }): React.JSX.Element {
  const [icon, area] = TILES[tool] ?? ["tool", "settings"];
  return <AreaTile icon={icon} area={area} />;
}

/** A folder by its own name; the whole path is in its title. */
export function folderName(path: string): string {
  return path.split(/[/\\]/).filter(Boolean).pop() ?? path;
}
