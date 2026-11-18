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
