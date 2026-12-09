// The workspaces window: reads the list and asks the shell to change it.

import "@fontsource-variable/inter";
import "./styles.css";

import { invoke } from "@tauri-apps/api/core";
import { createRoot } from "react-dom/client";
import { Workspaces, type Shell, type View } from "./Workspaces";

const SHELL: Shell = {
  open: (id) => invoke("places_switch", { id }),
  addLocal: (name) => invoke<View>("places_add_local", { name }),
  addServer: (address) => invoke<View>("places_add_server", { address }),
  remove: (id) => invoke<View>("places_remove", { id }),
};

const root = createRoot(document.getElementById("root")!);
void invoke<View>("places_get").then((view) => {
  root.render(<Workspaces view={view} shell={SHELL} />);
});
