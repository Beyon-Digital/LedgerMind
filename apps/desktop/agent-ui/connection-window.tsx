// The connection window: reads the saved choice and sends the new one to the shell.

import "@fontsource-variable/inter";
import "./styles.css";

import { invoke } from "@tauri-apps/api/core";
import { createRoot } from "react-dom/client";
import { ConnectionChoice, type View } from "./ConnectionChoice";

const root = createRoot(document.getElementById("root")!);
void invoke<View>("connection_get").then((view) => {
  root.render(
    <ConnectionChoice view={view} onChoose={(server) => invoke("connection_set", { server })} />,
  );
});
