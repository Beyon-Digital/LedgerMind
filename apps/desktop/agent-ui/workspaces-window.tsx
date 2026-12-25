// The workspaces window: reads the list, asks the shell to change it, and
// follows a backup or a restore while it runs.

import "@fontsource-variable/inter";
import "./styles.css";

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createRoot } from "react-dom/client";
import { today, type Shell, type Step, type View } from "./shell";
import { Workspaces } from "./Workspaces";

const SHELL: Shell = {
  begin: (name, setup) => invoke("places_begin", { name, setup }),
  open: (id) => invoke("places_switch", { id }),
  addLocal: (name, setup) => invoke("places_add_local", { name, setup }),
  addServer: (address) => invoke("places_add_server", { address }),
  remove: (id) => invoke("places_remove", { id }),
  reload: () => invoke("places_get"),
  backup: (id, includeKey) => invoke("books_backup", { id, includeKey, day: today() }),
  pickBackup: () => invoke("books_pick_backup"),
  restore: (id) => invoke("books_restore", { id }),
  putBack: (id) => invoke("books_put_back", { id }),
  forgetEarlier: (id) => invoke("books_forget_earlier", { id }),
  exportBooks: (id) => invoke("books_export", { id }),
  removeBooks: (id, name) => invoke("books_remove", { id, name }),
};

function Window({ view }: { view: View }): React.JSX.Element {
  const [step, setStep] = useState<Step | null>(null);
  useEffect(() => {
    const listening = listen<Step>("books-progress", (event) => setStep(event.payload));
    return () => void listening.then((stop) => stop());
  }, []);
  return <Workspaces view={view} shell={SHELL} step={step} onStart={() => setStep(null)} />;
}

const root = createRoot(document.getElementById("root")!);
void invoke<View>("places_get").then((view) => root.render(<Window view={view} />));
