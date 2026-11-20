import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useReducer,
  type ReactNode,
} from "react";

import {
  NO_RECORDS,
  currentRecord,
  recordKey,
  recordReducer,
  type RecordKind,
  type RecordRef,
} from "./copilot-record";

interface CopilotContextValue {
  /** The record the chip names, or `null`. */
  record: RecordRef | null;
  register: (record: RecordRef) => void;
  unregister: (record: Pick<RecordRef, "kind" | "id">) => void;
  /** The person removed the chip of the record on screen. */
  remove: () => void;
}

const CopilotContext = createContext<CopilotContextValue | null>(null);

/**
 * Holds the record a person has open, above the page and the docked panel, so
 * the chip outlives the panel opening and closing (requirement 7.3). A record
 * screen registers through [`useCopilotRecord`]; the composer reads the chip
 * through [`useCopilotRecordChip`].
 */
export function CopilotContextProvider({ children }: { children: ReactNode }): React.JSX.Element {
  const [state, dispatch] = useReducer(recordReducer, NO_RECORDS);
  const record = currentRecord(state);
  const register = useCallback(
    (next: RecordRef) => dispatch({ type: "register", record: next }),
    [],
  );
  const unregister = useCallback(
    (gone: Pick<RecordRef, "kind" | "id">) => dispatch({ type: "unregister", record: gone }),
    [],
  );
  const key = record ? recordKey(record) : null;
  const remove = useCallback(() => {
    if (key) dispatch({ type: "remove", key });
  }, [key]);
  const value = useMemo(
    () => ({ record, register, unregister, remove }),
    [record, register, unregister, remove],
  );
  return <CopilotContext.Provider value={value}>{children}</CopilotContext.Provider>;
}

/**
 * A record screen calls this with the record it shows once it has loaded, and
 * with `null` until then. The record is in context while the screen is mounted.
 * Outside a provider (a screen rendered on its own) it does nothing.
 */
export function useCopilotRecord(
  record: { kind: RecordKind; id: string; label: string } | null,
): void {
  const context = useContext(CopilotContext);
  const register = context?.register;
  const unregister = context?.unregister;
  const kind = record?.kind;
  const id = record?.id;
  const label = record?.label;
  // The record leaves context when its screen goes away or shows another record.
  useEffect(() => {
    if (!unregister || !kind || !id) return;
    return () => unregister({ kind, id });
  }, [unregister, kind, id]);
  // A new label for the same record updates the chip without forgetting that the
  // person removed it.
  useEffect(() => {
    if (!register || !kind || !id || !label) return;
    register({ kind, id, label });
  }, [register, kind, id, label]);
}

/** The chip for the composer: the record in context and how to remove it. */
export function useCopilotRecordChip(): { record: RecordRef | null; remove: () => void } {
  const context = useContext(CopilotContext);
  return { record: context?.record ?? null, remove: context?.remove ?? noop };
}

function noop(): void {}
