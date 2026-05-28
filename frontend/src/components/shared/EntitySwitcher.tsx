import { useState, useRef, useEffect } from "react";
import { ChevronDown } from "lucide-react";
import { useAuthStore } from "@/lib/stores/auth-store";
import { clsx } from "clsx";

export function EntitySwitcher() {
  const { organisation, activeEntity, setActiveEntity } = useAuthStore();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    function handleClick(e: MouseEvent) {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    }
    document.addEventListener("mousedown", handleClick);
    return () => document.removeEventListener("mousedown", handleClick);
  }, []);

  const entities = organisation?.entities ?? [];
  const displayName = activeEntity?.name ?? "Select Entity";

  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex items-center gap-1 rounded-lg border border-gray-300 bg-white px-3 py-1.5 text-sm font-medium text-gray-700 hover:bg-gray-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ledger-green"
      >
        {displayName}
        <ChevronDown className={clsx("h-4 w-4 transition-transform", open && "rotate-180")} />
      </button>
      {open && entities.length > 0 && (
        <div
          className="absolute right-0 top-full z-50 mt-1 w-56 rounded-lg border border-gray-200 bg-white py-1 shadow-lg"
          role="listbox"
        >
          {entities.map((entity) => (
            <button
              key={entity.id}
              type="button"
              role="option"
              aria-selected={activeEntity?.id === entity.id}
              onClick={() => { setActiveEntity(entity); setOpen(false); }}
              className={clsx(
                "block w-full text-left px-4 py-2 text-sm hover:bg-gray-100 focus-visible:bg-gray-100 focus-visible:outline-none",
                activeEntity?.id === entity.id ? "bg-gray-50 font-medium text-ledger-green" : "text-gray-700",
              )}
            >
              {entity.name}
              <span className="ml-2 text-xs text-gray-400">{entity.jurisdiction}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
