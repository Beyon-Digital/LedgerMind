import * as React from "react";
import type { LedgerGlyph } from "@finops/icons";
import type { LucideProps } from "lucide-react";

/** One of LedgerMind's own two-tone drawings (32 × 32, one colour), taking the
 * same props as a Lucide icon so the two can be swapped. The drawing keeps its
 * own line weight, so `strokeWidth` and the `stroke-icon` class do not thin it. */
export const LedgerSvg = React.forwardRef<SVGSVGElement, LucideProps & { glyph: LedgerGlyph }>(
  function LedgerSvg(
    { glyph, size = 24, color, strokeWidth, absoluteStrokeWidth, className, children, ...props },
    ref,
  ) {
    // Lucide's line settings are taken here so they never reach the drawing.
    void strokeWidth;
    void absoluteStrokeWidth;
    const named = Boolean(
      children || props["aria-label"] || props["aria-labelledby"] || props.role,
    );
    return (
      <svg
        ref={ref}
        xmlns="http://www.w3.org/2000/svg"
        viewBox="0 0 32 32"
        width={size}
        height={size}
        color={color}
        fill="none"
        aria-hidden={named ? undefined : true}
        className={["lucide", "lm-glyph", className].filter(Boolean).join(" ")}
        {...props}
      >
        {children}
        {glyph.soft ? (
          <path className="lm-glyph-soft" d={glyph.soft} fill="currentColor" fillOpacity={0.28} />
        ) : null}
        {glyph.line ? (
          <path
            d={glyph.line}
            fill="none"
            stroke="currentColor"
            // Small icons need a heavier line to hold their shape.
            strokeWidth={Number(size) < 20 ? 2.8 : 2.4}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        ) : null}
        {glyph.solid ? <path d={glyph.solid} fill="currentColor" /> : null}
      </svg>
    );
  },
);
