import { useModeStore } from "@/lib/stores/mode-store";
import { clsx } from "clsx";

export function ModeToggle() {
  const { simpleMode, toggleMode } = useModeStore();

  return (
    <button
      role="switch"
      aria-checked={simpleMode}
      onClick={toggleMode}
      className="relative flex items-center rounded-full bg-gray-200 p-0.5 text-xs font-medium transition-shadow focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ledger-green focus-visible:ring-offset-1"
      aria-label="Toggle Simple Mode"
    >
      <span
        className={clsx(
          "rounded-full px-3 py-1 transition-colors",
          simpleMode ? "bg-ledger-green text-white" : "text-gray-500",
        )}
      >
        Simple
      </span>
      <span
        className={clsx(
          "rounded-full px-3 py-1 transition-colors",
          !simpleMode ? "bg-credit-purple text-white" : "text-gray-500",
        )}
      >
        Pro
      </span>
    </button>
  );
}
