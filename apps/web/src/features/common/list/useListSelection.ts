import { useCallback, useState } from "react";
import { useRowSelection, type RowSelection } from "@finops/ui/primitives";

export interface ListSelection extends RowSelection<string> {
  /** Let go of these rows, whatever else changed meanwhile. */
  drop: (ids: readonly string[]) => void;
}

/** The chosen rows of a list; `ids` are the rows on screen. */
export function useListSelection(ids: readonly string[]): ListSelection {
  const [selected, setSelected] = useState<ReadonlySet<string>>(() => new Set());
  const selection = useRowSelection(ids, { selected, onSelectedChange: setSelected });
  const drop = useCallback(
    (gone: readonly string[]) =>
      setSelected((now) => new Set([...now].filter((id) => !gone.includes(id)))),
    [],
  );
  return { ...selection, drop };
}
