//! In the desktop app, the way from Settings to the open workspace's backups.
//! The shell's own window does the work: this page has no access to the disk.

import { Button, IconChip } from "@finops/ui/primitives";

import { desktop } from "../../lib/desktop";
import { isLocalRuntime } from "../../lib/runtime-config";

export function BooksOnThisComputer(): React.JSX.Element | null {
  // A server keeps its own books; an ordinary browser has no shell to open.
  if (!isLocalRuntime() || !desktop.info()) return null;
  return (
    <section aria-label="Backup" className="flex items-center gap-3">
      <IconChip icon="accounting" tone="muted" />
      <span className="min-w-0 flex-1 text-base font-medium text-text">
        Your books are on this computer only
      </span>
      <Button size="compact" onClick={desktop.books}>
        Back up or restore
      </Button>
    </section>
  );
}
