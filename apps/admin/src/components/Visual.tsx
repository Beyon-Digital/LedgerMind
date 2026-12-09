import type { ReactNode } from "react";

import { Heading } from "@astryxdesign/core/Heading";
import type { LucideIcon } from "lucide-react";

/* The shared visual vocabulary for finding things by sight. Icons and initials are always
 * decorative: the text beside them carries the meaning. */

export type ChipTone = "accent" | "solid" | "muted" | "success" | "warning" | "error";

export interface IconChipProps {
  icon?: LucideIcon;
  /** A person or company name: its initials are shown instead of an icon. */
  name?: string;
  size?: "sm" | "md" | "lg";
  tone?: ChipTone;
}

/** First letters of the first two words, or the first two characters of a single word. */
export function initialsOf(name: string): string {
  const words = name
    .trim()
    .split(/[\s@._-]+/)
    .filter(Boolean);
  const [first = "", second = ""] = words;
  return (second ? `${first[0]}${second[0]}` : first.slice(0, 2)).toUpperCase();
}

/** A rounded square that leads a row, heading or tile. */
export function IconChip({ icon: Icon, name, size = "md", tone = "accent" }: IconChipProps) {
  return (
    <span className="icon-chip" data-size={size} data-tone={tone} aria-hidden="true">
      {name !== undefined ? initialsOf(name) : Icon ? <Icon /> : null}
    </span>
  );
}

/** A chip beside a row's name, for table cells and card titles. */
export function NameCell({ children, ...chip }: IconChipProps & { children: ReactNode }) {
  return (
    <span className="name-cell">
      <IconChip size="sm" {...chip} />
      <span className="name-cell-text">{children}</span>
    </span>
  );
}

/** A section heading with its picture. */
export function SectionTitle({
  icon,
  level = 2,
  id,
  children,
}: {
  icon: LucideIcon;
  level?: 2 | 3;
  id?: string;
  children: ReactNode;
}) {
  return (
    <div className="section-title">
      <IconChip icon={icon} size="sm" />
      <Heading level={level} id={id}>
        {children}
      </Heading>
    </div>
  );
}
