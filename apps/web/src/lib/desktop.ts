//! What the desktop app lends the web app. The shell sets this on its own pages;
//! in a browser it is absent. The web app has no way into the shell except to
//! navigate to one of these links, which the shell takes instead of going there.

export interface DesktopPlace {
  id: string;
  name: string;
  server: boolean;
  current: boolean;
}

declare global {
  interface Window {
    __LEDGERMIND_DESKTOP__?: { places: DesktopPlace[] };
  }
}

const WORKSPACES = "ledgermind://workspaces";

export const desktop = {
  /** `null` outside the desktop app. A server's page is given no places. */
  info: (): { places: DesktopPlace[] } | null => window.__LEDGERMIND_DESKTOP__ ?? null,
  follow: (link: string): void => window.location.assign(link),
  /** The shell's window for adding and switching workspaces. */
  manage: (): void => desktop.follow(WORKSPACES),
  open: (id: string): void => desktop.follow(`${WORKSPACES}/switch/${encodeURIComponent(id)}`),
};
