// What the workspaces window knows and can ask of the shell. Files and folders
// are picked in the system's own dialogs, which the shell opens: this window
// never names a path.

export interface Place {
  id: string;
  name: string;
  /** `null` is a workspace on this computer. */
  server: string | null;
  /** The books a restore replaced are still kept. */
  earlier?: boolean;
}

/** What a restore or a removal did, said once after the app restarted. */
export type Notice =
  | { kind: "restored"; made_at: string; records: "readable" | "unreadable" | "none" }
  | { kind: "put_back" }
  | { kind: "removed"; workspace: string }
  /** `kept`: the books are certainly as they were. */
  | { kind: "failed"; error: string; kept: boolean };

export interface View {
  current: string;
  places: Place[];
  /** The current server did not answer when the app started. */
  unreachable: boolean;
  /** The current workspace is new, and opens once this is answered. */
  asks_setup?: boolean;
  notice?: Notice | null;
}

export interface Setup {
  country: string;
  currency: string;
  year_start_month: number;
}

/** What a backup says about itself. */
export interface About {
  workspace: string;
  made_at: string;
  ai_records_key: "included" | "left_out" | "none";
}

export type Step = "books" | "files" | "checking";

/** What the shell does. Each rejects with words to show; `null` means the
 * person closed the dialog. */
export interface Shell {
  begin: (name: string, setup: Setup) => Promise<unknown>;
  open: (id: string) => Promise<unknown>;
  addLocal: (name: string, setup: Setup) => Promise<View>;
  addServer: (address: string) => Promise<View>;
  remove: (id: string) => Promise<View>;
  reload: () => Promise<View>;
  backup: (id: string, includeKey: boolean) => Promise<{ file: string; about: About } | null>;
  pickBackup: () => Promise<About | null>;
  restore: (id: string) => Promise<Notice>;
  putBack: (id: string) => Promise<Notice>;
  forgetEarlier: (id: string) => Promise<unknown>;
  exportBooks: (id: string) => Promise<{ folder: string } | null>;
  removeBooks: (id: string, name: string) => Promise<Notice>;
}

/** The day on this computer, for a file's name. */
export const today = (now = new Date()): string =>
  [now.getFullYear(), now.getMonth() + 1, now.getDate()]
    .map((part) => String(part).padStart(2, "0"))
    .join("-");

export const when = (iso: string): string =>
  new Intl.DateTimeFormat("en-GB", { dateStyle: "medium", timeStyle: "short" }).format(
    new Date(iso),
  );

const RECORDS = " Records of earlier AI calls can’t be opened without their key.";

export function said(notice: Notice): { good: boolean; text: string } {
  switch (notice.kind) {
    case "restored":
      return {
        good: true,
        text: `Restored the books of ${when(notice.made_at)}.${notice.records === "unreadable" ? RECORDS : ""}`,
      };
    case "put_back":
      return { good: true, text: "The earlier books are back." };
    case "removed":
      return { good: true, text: `${notice.workspace} is removed.` };
    case "failed":
      return {
        good: false,
        text: notice.kept ? `${notice.error} Your books are as they were.` : notice.error,
      };
  }
}
