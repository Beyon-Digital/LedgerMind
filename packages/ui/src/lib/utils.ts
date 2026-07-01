import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

/**
 * `cn` — the canonical Shadcn class-name helper.
 *
 * Merges conditional class values (via `clsx`) and de-duplicates conflicting
 * Tailwind utility classes (via `tailwind-merge`) so later classes win.
 */
export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}
