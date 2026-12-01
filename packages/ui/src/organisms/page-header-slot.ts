import { createContext } from "react";

/** The app shell's header, offered to whichever page is open. With it, a
 * `PageHeader` draws its title and actions up there; without it (a page on its
 * own, or a test), the page draws them itself. */
export interface PageHeaderSlot {
  title: HTMLElement | null;
  actions: HTMLElement | null;
  /** The header shows one page's title at a time: the earliest claim wins. */
  owner: string | null;
  claim: (id: string) => () => void;
}

export const PageHeaderSlotContext = createContext<PageHeaderSlot | null>(null);
