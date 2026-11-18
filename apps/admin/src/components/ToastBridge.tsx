import { useEffect } from "react";

import { useToast } from "@astryxdesign/core/Toast";

import { setToastSink } from "@/lib/notify";

/**
 * Connects mutation results to Astryx's toast viewport. Success toasts hide after a few
 * seconds; error toasts stay until dismissed. Mount once, inside the theme.
 */
export function ToastBridge() {
  const showToast = useToast();
  useEffect(() => {
    setToastSink(({ kind, message, id }) => {
      showToast({
        body: message,
        type: kind === "error" ? "error" : "info",
        isAutoHide: kind !== "error",
        ...(id ? { uniqueID: id } : {}),
      });
    });
    return () => setToastSink(null);
  }, [showToast]);
  return null;
}
