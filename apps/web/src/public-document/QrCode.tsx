//! A QR code as one drawing. Always black on white with its quiet margin, in
//! either theme: a camera has to read it.

import { useMemo } from "react";
import { toQR } from "toqr";

const MARGIN = 4;

export function qrPath(text: string): { size: number; path: string } {
  const cells = toQR(text);
  const size = Math.sqrt(cells.length);
  let path = "";
  for (let y = 0; y < size; y += 1) {
    for (let x = 0; x < size; x += 1) {
      if (cells[y * size + x]) path += `M${x + MARGIN} ${y + MARGIN}h1v1h-1z`;
    }
  }
  return { size: size + 2 * MARGIN, path };
}

export function QrCode({ text, label }: { text: string; label: string }): React.JSX.Element {
  const { size, path } = useMemo(() => qrPath(text), [text]);
  return (
    <svg
      role="img"
      aria-label={label}
      viewBox={`0 0 ${size} ${size}`}
      shapeRendering="crispEdges"
      className="block w-full rounded-lg"
    >
      <rect width={size} height={size} fill="#ffffff" />
      <path d={path} fill="#000000" />
    </svg>
  );
}
