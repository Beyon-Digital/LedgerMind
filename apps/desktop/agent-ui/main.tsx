// Draws the agent host's state and sends the person's clicks back through the
// shell.

import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "./styles.css";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import type { Snapshot } from "../../../packages/agent-host/src/host.ts";
import { App, type Actions } from "./App";

const STARTING: Snapshot = {
  ready: false,
  error: null,
  folders: [],
  sites: [],
  viewOnly: [],
  defaultViewOnlyCount: 0,
  mcpAccess: false,
  server: null,
  model: null,
  schedules: [],
  working: false,
  items: [],
  approval: null,
  importOffer: null,
};

const ACTIONS: Actions = {
  request: (method, params = {}) => invoke("agent_request", { method, params }),
  native: (command, args = {}) => invoke(command, args),
};

function Window(): React.JSX.Element {
  const [state, setState] = useState(STARTING);
  useEffect(() => {
    const stopListening = listen<Snapshot>("agent-state", (event) => setState(event.payload));
    void invoke<Snapshot | null>("agent_state").then((now) => {
      if (now) setState(now);
    });
    return () => {
      void stopListening.then((stop) => stop());
    };
  }, []);
  return <App state={state} actions={ACTIONS} />;
}

createRoot(document.getElementById("root")!).render(<Window />);
