import type { LucideIcon } from "lucide-react";
import * as React from "react";

import { cn } from "../lib/utils";
import { buttonVariants } from "./button";

export interface FilePickerProps {
  label: string;
  /** Comma-separated types and extensions, as an `<input accept>`. */
  accept?: string;
  multiple?: boolean;
  disabled?: boolean;
  icon?: LucideIcon;
  variant?: "primary" | "secondary" | "ghost";
  size?: "default" | "compact";
  className?: string;
  /** The chosen files. Called once per choice, then the choice is cleared, so
   * the same file can be chosen again. */
  onFiles: (files: File[]) => void;
}

/**
 * A button that opens the file dialog, in place of the browser's own "Choose
 * file / No file chosen" control. The input stays in the page, named by the
 * label, so keyboards, screen readers and tests reach it as before.
 */
export function FilePicker({
  label,
  accept,
  multiple = false,
  disabled = false,
  icon: Icon,
  variant = "secondary",
  size = "default",
  className,
  onFiles,
}: FilePickerProps): React.JSX.Element {
  return (
    <label
      data-slot="file-picker"
      aria-disabled={disabled || undefined}
      className={cn(
        buttonVariants({ variant, size }),
        "cursor-pointer has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-accent",
        disabled && "pointer-events-none opacity-50",
        className,
      )}
    >
      {Icon ? <Icon aria-hidden="true" /> : null}
      {label}
      <input
        type="file"
        className="sr-only"
        accept={accept}
        multiple={multiple}
        disabled={disabled}
        onChange={(event) => {
          const files = Array.from(event.target.files ?? []);
          event.target.value = "";
          if (files.length > 0) onFiles(files);
        }}
      />
    </label>
  );
}
