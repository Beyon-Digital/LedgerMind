"use client";

import { useModeStore } from "../../../lib/stores/mode-store";

export default function ReconciliationPage(): JSX.Element {
  const { simpleMode } = useModeStore();
  return <div>{simpleMode ? "Guided reconciliation" : "Match transaction grid"}</div>;
}
