//! Trimming in one pass. A pattern like `/0+$/` retries from every character of
//! a long run, so a crafted value could hold the screen up.

/** `text` without any of `chars` at its end. */
export function trimEnd(text: string, chars: string): string {
  let end = text.length;
  while (end > 0 && chars.includes(text.charAt(end - 1))) end -= 1;
  return text.slice(0, end);
}

/** `text` without any of `chars` at either end. */
export function trimEnds(text: string, chars: string): string {
  const kept = trimEnd(text, chars);
  let start = 0;
  while (start < kept.length && chars.includes(kept.charAt(start))) start += 1;
  return kept.slice(start);
}

/** `9.0000` as `9`, `2.5000` as `2.5`, `20` as `20`. Text in, text out. */
export function plainDecimal(value: string): string {
  if (!value.includes(".")) return value;
  const kept = trimEnd(value, "0");
  return kept.endsWith(".") ? kept.slice(0, -1) : kept;
}
