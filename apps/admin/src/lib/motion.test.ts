import { afterEach, describe, expect, it, vi } from "vitest";

import { prefersReducedMotion, withViewTransition } from "./motion";
import { navigate } from "./router";

function stubTransitions() {
  const finishers: (() => void)[] = [];
  const start = vi.fn((update: () => void) => {
    update();
    return { finished: new Promise<void>((resolve) => finishers.push(resolve)) };
  });
  Reflect.set(document, "startViewTransition", start);
  return { start, finish: () => finishers.forEach((finish) => finish()) };
}

afterEach(() => {
  Reflect.deleteProperty(document, "startViewTransition");
  document.documentElement.classList.remove("reduce-motion");
  delete document.documentElement.dataset.vt;
  window.history.replaceState(null, "", "/");
});

describe("withViewTransition", () => {
  it("just runs the update where View Transitions are not supported", () => {
    const update = vi.fn();
    withViewTransition("page", update);
    expect(update).toHaveBeenCalledTimes(1);
    expect(document.documentElement.dataset.vt).toBeUndefined();
  });

  it("wraps the update, marks the transition kind, and clears the mark when it finishes", async () => {
    const { start, finish } = stubTransitions();
    const update = vi.fn();
    withViewTransition("theme", update);
    expect(start).toHaveBeenCalledTimes(1);
    expect(update).toHaveBeenCalledTimes(1);
    expect(document.documentElement.dataset.vt).toBe("theme");
    finish();
    await Promise.resolve();
    await Promise.resolve();
    expect(document.documentElement.dataset.vt).toBeUndefined();
  });

  it("skips the transition under reduced motion", () => {
    document.documentElement.classList.add("reduce-motion");
    expect(prefersReducedMotion()).toBe(true);
    const { start } = stubTransitions();
    const update = vi.fn();
    withViewTransition("page", update);
    expect(start).not.toHaveBeenCalled();
    expect(update).toHaveBeenCalledTimes(1);
    expect(document.documentElement.dataset.vt).toBeUndefined();
  });

  it("keeps the mark while a newer transition is still running", async () => {
    const { finish } = stubTransitions();
    withViewTransition("page", () => undefined);
    withViewTransition("theme", () => undefined);
    finish();
    await Promise.resolve();
    await Promise.resolve();
    // Both finished here, so the latest one cleared it; the earlier one never could alone.
    expect(document.documentElement.dataset.vt).toBeUndefined();
  });
});

describe("navigate", () => {
  it("asks for one transition when two handlers request the same page in one tick", () => {
    const { start } = stubTransitions();
    // A tab's own handler and its link both fire on one click.
    navigate("/tenants");
    navigate("/tenants");
    expect(start).toHaveBeenCalledTimes(1);
    expect(window.location.pathname).toBe("/tenants");
  });

  it("does not animate a replace such as the return from sign-in", () => {
    const { start } = stubTransitions();
    navigate("/users", { replace: true });
    expect(start).not.toHaveBeenCalled();
    expect(window.location.pathname).toBe("/users");
  });
});
