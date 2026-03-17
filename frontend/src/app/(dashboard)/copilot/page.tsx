"use client";

import { AIAssistant } from "../../../components/simple-mode/AIAssistant";
import { CopilotPanel } from "../../../components/shared/CopilotPanel";
import { useModeStore } from "../../../lib/stores/mode-store";

export default function CopilotPage(): JSX.Element {
  const { simpleMode } = useModeStore();
  return simpleMode ? <AIAssistant /> : <CopilotPanel />;
}
