import type { IconName } from "@finops/icons";
import { Icon } from "../components/icon";

/** Translate the agent surface's public vocabulary into the shared artwork.
 * Keep the explicit mapping: unknown server-supplied names must still render
 * the unobtrusive fallback instead of throwing in the shared glyph lookup. */
const ICONS: Record<string, IconName> = {
  check: "check",
  x: "close",
  warning: "warning",
  info: "info",
  success: "success",
  error: "error",
  file: "file",
  image: "image",
  link: "link",
  tool: "tool",
  clock: "clock",
  spinner: "spinner",
  artifact: "artifact",
  citation: "citation",
  attachment: "attachment",
  send: "send",
  copy: "copy",
  chevron: "chevron",
  star: "star",
};

const SIZE_PX: Record<string, number> = { sm: 12, md: 16, lg: 20 };

export interface AiuxIconProps {
  name: string;
  size?: "sm" | "md" | "lg" | undefined;
  /** Extra accessible label; omit for decorative use. */
  label?: string | undefined;
}

export function AiuxIcon({ name, size = "md", label }: AiuxIconProps) {
  const px = SIZE_PX[size] ?? 16;
  const icon = Object.hasOwn(ICONS, name) ? ICONS[name] : undefined;
  const labelled = label !== undefined && label !== "";
  const accessibility = {
    "aria-hidden": labelled ? undefined : (true as const),
    role: labelled ? "img" : undefined,
    "aria-label": labelled ? label : undefined,
  };

  if (icon) {
    return <Icon name={icon} size={px} className="aiux-icon" {...accessibility} />;
  }

  return (
    <svg
      className="aiux-icon"
      width={px}
      height={px}
      viewBox="0 0 16 16"
      focusable="false"
      {...accessibility}
    >
      <circle cx="8" cy="8" r="3" fill="currentColor" />
    </svg>
  );
}
