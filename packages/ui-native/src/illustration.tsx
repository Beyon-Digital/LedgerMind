import React from "react";
import Svg, { Path } from "react-native-svg";
import {
  illustrationArtwork,
  type IllustrationName,
  type IllustrationTone,
} from "@finops/icons";
import { useTheme } from "./theme";

export interface IllustrationProps {
  name: IllustrationName;
  width?: number;
  /** Omit for artwork accompanying equivalent visible copy. */
  label?: string;
}

/** The same vector plates as the web kit, resolved through native theme tokens. */
export function Illustration({
  name,
  width = 160,
  label,
}: IllustrationProps): React.JSX.Element {
  const { colors } = useTheme();
  const palette: Record<IllustrationTone, string> = {
    paper: colors.surfacePrimary,
    surface: colors.surfaceSecondary,
    line: colors.borderStrong,
    ink: colors.textSecondary,
    accent: colors.accentStrong,
    tint: colors.accentSubtle,
  };
  const artwork = illustrationArtwork[name];
  return (
    <Svg
      width={width}
      height={width * 0.75}
      viewBox={artwork.viewBox}
      accessible={!!label}
      accessibilityLabel={label}
      accessibilityRole={label ? "image" : undefined}
      accessibilityElementsHidden={!label}
      importantForAccessibility={label ? "yes" : "no-hide-descendants"}
    >
      {artwork.paths.map((path, i) => (
        <Path
          key={i}
          d={path.d}
          fill={path.fill ? palette[path.fill] : "none"}
          stroke={path.stroke ? palette[path.stroke] : "none"}
          strokeWidth={path.strokeWidth ?? 1.5}
          strokeLinecap="round"
          strokeLinejoin="round"
          opacity={path.opacity}
        />
      ))}
    </Svg>
  );
}
