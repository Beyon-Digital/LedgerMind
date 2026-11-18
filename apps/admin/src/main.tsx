import "@astryxdesign/core/reset.css";
import "@astryxdesign/core/astryx.css";
import "./themes/ledgermind/ledgermind.css";
import "./styles/admin-theme.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App, configureApi, createQueryClient } from "./app/App";

configureApi();

const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element");

createRoot(root).render(
  <StrictMode>
    <App queryClient={createQueryClient()} />
  </StrictMode>,
);
