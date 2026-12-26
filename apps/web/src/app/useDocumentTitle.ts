import { useEffect } from "react";

const APP_NAME = "LedgerMind";

/** The browser tab's title: the open screen's name, then the app's. Once the
 * part of the app that names screens is gone, the title is the app's alone. */
export function useDocumentTitle(screen: string | null | undefined): void {
  useEffect(() => {
    document.title = screen ? `${screen} · ${APP_NAME}` : APP_NAME;
    return () => {
      document.title = APP_NAME;
    };
  }, [screen]);
}
