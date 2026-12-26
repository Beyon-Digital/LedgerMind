//! Keyboard shortcuts: `g` then a letter goes to a section, `n` then a letter
//! starts something, `/` searches and `?` shows them all. They are plain keys,
//! so they never answer while a person types, chooses from a list or has a
//! dialog open, and they can be turned off (WCAG 2.1.4). ⌘K and ⌘J are the
//! shell's own and always work.

import { useEffect, useRef, useSyncExternalStore } from "react";

import { COPILOT, INBOX, SETTINGS, type Section, type SectionId } from "./nav";

const SECTION_KEYS: Record<SectionId, string> = {
  copilot: "o",
  inbox: "i",
  clients: "f",
  home: "h",
  sales: "s",
  purchases: "p",
  banking: "b",
  items: "m",
  reports: "r",
  accounting: "a",
  tax: "t",
  contacts: "c",
  settings: "e",
};

export interface Shortcut {
  /** Pressed one after another. */
  keys: readonly string[];
  label: string;
  run: () => void;
}
export interface ShortcutGroup {
  label: string;
  shortcuts: Shortcut[];
}

export function shortcutGroups({
  sections,
  go,
  search,
  switchWorkspace,
  help,
}: {
  /** The menu as this person has it. */
  sections: readonly Section[];
  go: (href: string) => void;
  search: () => void;
  switchWorkspace: () => void;
  help: () => void;
}): ShortcutGroup[] {
  return [
    {
      label: "Go to",
      shortcuts: [COPILOT, INBOX, ...sections, SETTINGS].map((section) => ({
        keys: ["g", SECTION_KEYS[section.id]],
        label: section.label,
        run: () => go(section.href),
      })),
    },
    {
      label: "Create",
      shortcuts: [
        { keys: ["n", "i"], label: "New invoice", run: () => go("/app/money/invoices/new") },
        { keys: ["n", "b"], label: "New bill", run: () => go("/app/money/bills/new") },
      ],
    },
    {
      label: "Anywhere",
      shortcuts: [
        { keys: ["/"], label: "Search", run: search },
        { keys: ["g", "w"], label: "Switch workspace", run: switchWorkspace },
        { keys: ["?"], label: "Keyboard shortcuts", run: help },
      ],
    },
  ];
}

/** How long the second key may take. */
const PAUSE = 1500;

/** Where a plain key belongs to the control: text, or a list that jumps to what
 * is typed. */
const TAKES_KEYS =
  "input,textarea,select,[contenteditable],[role=textbox],[role=searchbox],[role=combobox]," +
  "[role=listbox],[role=menu],[role=menuitem],[role=slider],[role=spinbutton]";
/** Something is open over the page and has the keyboard. */
const OVERLAY =
  "[role=dialog][data-state=open],[role=alertdialog][data-state=open],[role=menu][data-state=open],[role=listbox][data-state=open]";

function belongsElsewhere(event: KeyboardEvent): boolean {
  if (event.defaultPrevented || event.isComposing || event.repeat) return true;
  if (event.metaKey || event.ctrlKey || event.altKey) return true;
  const target = event.target;
  if (target instanceof Element && target.closest(TAKES_KEYS)) return true;
  return document.querySelector(OVERLAY) !== null;
}

/** Listen for the shortcuts while `enabled`. */
export function useShortcuts(groups: readonly ShortcutGroup[], enabled: boolean): void {
  const current = useRef(groups);
  current.current = groups;
  useEffect(() => {
    if (!enabled) return undefined;
    let pressed: string[] = [];
    let timer: ReturnType<typeof setTimeout> | undefined;
    const forget = () => {
      pressed = [];
      clearTimeout(timer);
    };
    const onKey = (event: KeyboardEvent) => {
      // Shift alone is how `?` is typed on most keyboards.
      if (event.key === "Shift") return;
      if (belongsElsewhere(event)) {
        forget();
        return;
      }
      const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
      const all = current.current.flatMap((group) => group.shortcuts);
      const after = (keys: readonly string[]) =>
        all.filter((shortcut) => keys.every((one, at) => shortcut.keys[at] === one));
      // A key that does not continue what was pressed starts afresh.
      const next = after([...pressed, key]).length > 0 ? [...pressed, key] : [key];
      const matches = after(next);
      forget();
      const exact = matches.find((shortcut) => shortcut.keys.length === next.length);
      if (exact) {
        event.preventDefault();
        exact.run();
      } else if (matches.length > 0) {
        pressed = next;
        timer = setTimeout(forget, PAUSE);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      forget();
      window.removeEventListener("keydown", onKey);
    };
  }, [enabled]);
}

const OFF_KEY = "ledgermind.shortcuts.off";
const listeners = new Set<() => void>();
let off = (() => {
  try {
    return localStorage.getItem(OFF_KEY) === "1";
  } catch {
    return false;
  }
})();

/** Whether plain-key shortcuts answer on this device. It is how a person uses a
 * keyboard, not whose books are open, so it outlives sign-out. */
export function useShortcutsOn(): [boolean, (on: boolean) => void] {
  const on = useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => !off,
  );
  return [
    on,
    (next) => {
      off = !next;
      try {
        if (next) localStorage.removeItem(OFF_KEY);
        else localStorage.setItem(OFF_KEY, "1");
      } catch {
        /* storage is unavailable: the choice lasts until the page reloads */
      }
      for (const listener of listeners) listener();
    },
  ];
}
