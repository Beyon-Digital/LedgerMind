import { X, Clock, User, FileText } from "lucide-react";
import type { AuditLogEntry } from "@/types";

interface AuditTrailDrawerProps {
  open: boolean;
  onClose: () => void;
  entries: AuditLogEntry[];
  title?: string;
}

export function AuditTrailDrawer({ open, onClose, entries, title = "Audit Trail" }: AuditTrailDrawerProps) {
  if (!open) return null;

  return (
    <>
      <div className="fixed inset-0 z-40 bg-black/30" onClick={onClose} aria-hidden="true" />
      <div className="fixed inset-y-0 right-0 z-50 w-96 bg-white shadow-xl border-l border-gray-200 flex flex-col">
        <div className="flex items-center justify-between border-b border-gray-200 px-4 py-3">
          <h3 className="font-semibold text-gray-900">{title}</h3>
          <button
            onClick={onClose}
            className="rounded-md p-1 text-gray-400 hover:text-gray-600 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-gray-300"
            aria-label="Close audit trail"
          >
            <X className="h-5 w-5" />
          </button>
        </div>

        <div className="flex-1 overflow-y-auto p-4">
          {entries.length === 0 && (
            <p className="text-sm text-gray-400 text-center mt-8">No audit events found</p>
          )}
          <div className="relative">
            <div className="absolute left-4 top-0 bottom-0 w-0.5 bg-gray-200" />
            {entries.map((entry, i) => (
              <div key={entry.id} className="relative pl-10 pb-6">
                <div className="absolute left-2.5 top-1 h-3 w-3 rounded-full bg-debit-blue ring-2 ring-white" />
                <div className="rounded-lg border border-gray-200 bg-gray-50 p-3">
                  <div className="flex items-center gap-2 mb-1">
                    <FileText className="h-3.5 w-3.5 text-gray-500" />
                    <span className="text-xs font-semibold text-gray-800">{entry.eventType}</span>
                  </div>
                  <div className="flex items-center gap-3 text-xs text-gray-500">
                    <span className="flex items-center gap-1">
                      <User className="h-3 w-3" /> {entry.actorName}
                    </span>
                    <span className="flex items-center gap-1">
                      <Clock className="h-3 w-3" /> {new Date(entry.occurredAt).toLocaleString()}
                    </span>
                  </div>
                  {Object.keys(entry.payload).length > 0 && (
                    <pre className="mt-2 rounded bg-white p-2 text-xs text-gray-600 overflow-x-auto border border-gray-100">
                      {JSON.stringify(entry.payload, null, 2)}
                    </pre>
                  )}
                </div>
              </div>
            ))}
          </div>
        </div>
      </div>
    </>
  );
}
