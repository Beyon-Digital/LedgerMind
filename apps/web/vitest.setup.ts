import "@testing-library/jest-dom/vitest";

import { cleanup, configure } from "@testing-library/react";
import { afterEach, beforeEach } from "vitest";

import { setDateLocale } from "./src/lib/dates";

// A busy build machine can take more than the usual second to draw a dialog.
// Waiting longer changes nothing for a test that passes, and only a real
// failure takes the whole of it.
configure({ asyncUtilTimeout: 5_000 });

// The app writes dates in the person's own locale. Tests pin one here, so an
// expected date reads the same on every machine.
beforeEach(() => {
  setDateLocale("en-US");
});

// Unmount React trees between tests so each test starts from a clean DOM.
afterEach(() => {
  cleanup();
});

// jsdom lacks these browser APIs; Radix (popover, select, dialog) and cmdk use them.
class ResizeObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
}
globalThis.ResizeObserver ??= ResizeObserverStub as unknown as typeof ResizeObserver;
Element.prototype.scrollIntoView ??= function scrollIntoView() {};
Element.prototype.hasPointerCapture ??= () => false;
Element.prototype.setPointerCapture ??= () => {};
Element.prototype.releasePointerCapture ??= () => {};
