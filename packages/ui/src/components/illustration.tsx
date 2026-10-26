import * as React from "react";
import { illustrationArtwork, type IllustrationName, type IllustrationTone } from "@finops/icons";

const colors: Record<IllustrationTone, string> = {
  paper: "var(--lm-surface-primary)",
  surface: "var(--lm-surface-secondary)",
  line: "var(--lm-border-strong)",
  ink: "var(--lm-text-secondary)",
  accent: "var(--lm-accent-strong)",
  tint: "var(--lm-accent-subtle)",
};

export interface IllustrationProps extends Omit<React.SVGAttributes<SVGSVGElement>, "name"> {
  name: IllustrationName;
  /** Omit for artwork accompanying equivalent visible copy. */
  label?: string;
}

/** Shared paper/ledger artwork. Decorative by default; never a status indicator. */
export function Illustration({ name, width = 160, label, style, ...props }: IllustrationProps) {
  const artwork = illustrationArtwork[name];
  return (
    <svg
      width={width}
      viewBox={artwork.viewBox}
      fill="none"
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      focusable="false"
      style={{ display: "block", maxWidth: "100%", height: "auto", flexShrink: 0, ...style }}
      {...props}
    >
      {artwork.paths.map((path, i) => (
        <path
          key={i}
          d={path.d}
          fill={path.fill ? colors[path.fill] : "none"}
          stroke={path.stroke ? colors[path.stroke] : "none"}
          strokeWidth={path.strokeWidth ?? 1.5}
          strokeLinecap="round"
          strokeLinejoin="round"
          opacity={path.opacity}
        />
      ))}
    </svg>
  );
}
