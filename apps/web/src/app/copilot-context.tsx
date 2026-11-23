import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { navigate, usePathname } from "../lib/router";
import {
  NO_RECORDS,
  contextSearch,
  currentRecord,
  recordKey,
  recordReducer,
  type RecordKind,
  type RecordRef,
} from "./copilot-record";

/** What a person asked of Copilot from a page: to open on a record, or on its add
 * menu. The shell decides how: docked beside the page from 1280px, the full-page
 * Copilot below it. */
export interface CopilotRequest {
  record?: RecordRef;
  addMenu?: boolean;
}

type Opener = (request: CopilotRequest) => void;

interface CopilotContextValue {
  /** The record the chip names, or `null`. */
  record: RecordRef | null;
  register: (record: RecordRef) => void;
  unregister: (record: Pick<RecordRef, "kind" | "id">) => void;
  /** The person removed the chip of the record on screen. */
  remove: () => void;
  /** Open Copilot on a record a list row names (a change Copilot made, which has
   * no screen of its own). */
  ask: (record: RecordRef) => void;
  /** Open Copilot with its add menu open, to hand it a document. */
  handDocument: () => void;
  /** The shell tells the provider how to open Copilot. */
  setOpener: (opener: Opener | null) => void;
  /** A page asked for the add menu and the composer has not opened it yet. */
  addMenuPending: boolean;
  consumeAddMenu: () => void;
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
  const opener = useRef<Opener | null>(null);
  const setOpener = useCallback((next: Opener | null) => {
    opener.current = next;
  }, []);
  const [addMenuPending, setAddMenuPending] = useState(false);
  const consumeAddMenu = useCallback(() => setAddMenuPending(false), []);
  const ask = useCallback((asked: RecordRef) => {
    dispatch({ type: "ask", record: asked });
    if (opener.current) opener.current({ record: asked });
    else navigate(`/app/ask?${contextSearch(asked)}`);
  }, []);
  const handDocument = useCallback(() => {
    setAddMenuPending(true);
    if (opener.current) opener.current({ addMenu: true });
    else navigate("/app/ask");
  }, []);
  // What a page's rows handed to Copilot goes when the person leaves the page.
  const path = usePathname();
  useEffect(() => dispatch({ type: "leave" }), [path]);
  const value = useMemo(
    () => ({
      record,
      register,
      unregister,
      remove,
      ask,
      handDocument,
      setOpener,
      addMenuPending,
      consumeAddMenu,
    }),
    [
      record,
      register,
      unregister,
      remove,
      ask,
      handDocument,
      setOpener,
      addMenuPending,
      consumeAddMenu,
    ],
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

/** The shell calls this with how it opens Copilot for a request from a page. */
export function useCopilotOpener(opener: Opener): void {
  const setOpener = useContext(CopilotContext)?.setOpener;
  useEffect(() => {
    if (!setOpener) return;
    setOpener(opener);
    return () => setOpener(null);
  }, [setOpener, opener]);
}

/** Hand something to Copilot from a page: a change it made ("Correct", "Ask
 * Copilot to do it") or a document (the empty states). Outside the shell the
 * full-page Copilot opens instead. */
export function useHandToCopilot(): {
  ask: (record: RecordRef) => void;
  handDocument: () => void;
} {
  const context = useContext(CopilotContext);
  const ask = context?.ask;
  const handDocument = context?.handDocument;
  return useMemo(
    () => ({
      ask: ask ?? ((record: RecordRef) => navigate(`/app/ask?${contextSearch(record)}`)),
      handDocument: handDocument ?? (() => navigate("/app/ask")),
    }),
    [ask, handDocument],
  );
}

/** The composer asks whether a page requested its add menu. */
export function useAddMenuRequest(): { pending: boolean; consume: () => void } {
  const context = useContext(CopilotContext);
  return { pending: context?.addMenuPending ?? false, consume: context?.consumeAddMenu ?? noop };
}
