import { useRef, useState, type DragEvent } from "react";

/** Files dragged onto the conversation. `active` is true while they are over it;
 * dragged text and links are ignored. */
export function useFileDrop(onFiles: (files: File[]) => void, enabled: boolean) {
  const [active, setActive] = useState(false);
  // Entering a child fires another enter before the parent's leave.
  const depth = useRef(0);
  const applies = (event: DragEvent) => enabled && event.dataTransfer.types.includes("Files");

  return {
    active: active && enabled,
    props: {
      onDragEnter: (event: DragEvent) => {
        if (!applies(event)) return;
        depth.current += 1;
        setActive(true);
      },
      onDragOver: (event: DragEvent) => {
        if (!applies(event)) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "copy";
      },
      onDragLeave: () => {
        depth.current = Math.max(0, depth.current - 1);
        if (depth.current === 0) setActive(false);
      },
      onDrop: (event: DragEvent) => {
        if (!applies(event)) return;
        event.preventDefault();
        depth.current = 0;
        setActive(false);
        const files = Array.from(event.dataTransfer.files);
        if (files.length > 0) onFiles(files);
      },
    },
  };
}
