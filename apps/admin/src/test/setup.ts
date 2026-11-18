import "@testing-library/jest-dom/vitest";

import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach, vi } from "vitest";

import { resetClientEnvironment } from "@finops/api-client";

import { clearLocalSession, setLocationAssign } from "@/lib/auth";

import { installMatchMedia, setViewportWidth } from "./viewport";

// jsdom lacks these browser APIs, which Astryx components use for layout and focus.
class ResizeObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
}
globalThis.ResizeObserver ??= ResizeObserverStub as unknown as typeof ResizeObserver;

installMatchMedia();

// jsdom does not implement the modal <dialog> API.
const dialogProto = window.HTMLDialogElement.prototype;
dialogProto.showModal ??= function showModal(this: HTMLDialogElement) {
  this.setAttribute("open", "");
};
dialogProto.show ??= function show(this: HTMLDialogElement) {
  this.setAttribute("open", "");
};
dialogProto.close ??= function close(this: HTMLDialogElement) {
  this.removeAttribute("open");
  this.dispatchEvent(new Event("close"));
};

// jsdom's selector engine has no :modal pseudo-class. Treat it as an open dialog.
const nativeMatches = Element.prototype.matches;
Element.prototype.matches = function matches(this: Element, selector: string) {
  return nativeMatches.call(this, selector.replaceAll(":modal", "[open]"));
};

beforeEach(() => {
  setViewportWidth(1280);
  window.sessionStorage.clear();
  window.history.replaceState(null, "", "/");
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  setLocationAssign();
  clearLocalSession();
  resetClientEnvironment();
});
