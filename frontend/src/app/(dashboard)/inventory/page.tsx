"use client";

import { useModeStore } from "../../../lib/stores/mode-store";

export default function InventoryPage(): JSX.Element {
  const { simpleMode } = useModeStore();
  return <div>{simpleMode ? "Inventory cards" : "Inventory ledger table"}</div>;
}
