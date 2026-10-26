import * as React from "react";
import { glyphFor, type IconName } from "@finops/icons";

export interface IconProps extends React.SVGAttributes<SVGSVGElement> {
  name: IconName;
  /** Rendered square size in px (design default: 18 controls / 14 sparkles). */
  size?: number;
}

/** LedgerMind icon — shared, optically inset vector glyphs; `currentColor`
 * keeps controls and navigation aligned with semantic text tokens. */
export function Icon({ name, size = 18, ...props }: IconProps): React.JSX.Element {
  const glyph = glyphFor(name);
  return (
    <svg
      width={size}
      height={size}
      viewBox={glyph.viewBox}
      fill="none"
      aria-hidden="true"
      focusable="false"
      {...props}
    >
      {glyph.stroke?.map((v, i) => (
        <path
          key={`s${i}`}
          d={v.d}
          stroke="currentColor"
          strokeWidth={v.strokeWidth ?? 1.8}
          strokeLinecap="round"
          strokeLinejoin="round"
          fill="none"
        />
      ))}
      {glyph.fill?.map((v, i) => <path key={`f${i}`} d={v.d} fill="currentColor" />)}
    </svg>
  );
}
