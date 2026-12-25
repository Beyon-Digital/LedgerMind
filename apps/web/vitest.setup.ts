import "@testing-library/jest-dom/vitest";

import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach } from "vitest";

import { setDateLocale } from "./src/lib/dates";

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
