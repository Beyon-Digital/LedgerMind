"use client";

import { useModeStore } from "../../../lib/stores/mode-store";

export default function PayrollPage(): JSX.Element {
  const { simpleMode } = useModeStore();
  return <div>{simpleMode ? "Payroll wizard" : "Payroll run controls"}</div>;
}
