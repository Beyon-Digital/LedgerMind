import { createElement } from "react";

import { Text } from "@astryxdesign/core/Text";
import { cleanup, render } from "@testing-library/react";
import { expect } from "vitest";

interface TextQueries {
  findAllByText: (text: string | RegExp) => Promise<HTMLElement[]>;
}

/**
 * Assert a message is shown. Astryx dialogs mirror status text into an assertive live
 * region for screen readers, so the same text can legitimately appear twice.
 */
export async function expectMessage(scope: TextQueries, text: string | RegExp): Promise<void> {
  expect((await scope.findAllByText(text)).length).toBeGreaterThan(0);
}

/**
 * The class Astryx adds for `hasTabularNumbers`, found by rendering the same text with and
 * without it, so a test can prove figures use tabular numerals without naming a hash.
 */
export function tabularNumbersClass(): string {
  const { container } = render(
    createElement(
      "div",
      null,
      createElement(Text, { hasTabularNumbers: true, children: "1" }),
      createElement(Text, { children: "1" }),
    ),
  );
  const [withTabular, plain] = Array.from(container.querySelectorAll(".astryx-text"));
  const plainClasses = new Set(plain?.classList ?? []);
  const added = Array.from(withTabular?.classList ?? []).filter((name) => !plainClasses.has(name));
  cleanup();
  expect(added).toHaveLength(1);
  return added[0] as string;
}
