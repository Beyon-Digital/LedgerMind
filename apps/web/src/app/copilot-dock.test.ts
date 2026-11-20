import fc from "fast-check";
import { describe, expect, it } from "vitest";

import {
  clampPanelWidth,
  DEFAULT_PREFS,
  loadPanelPrefs,
  PANEL_DEFAULT,
  PANEL_MAX,
  PANEL_MIN,
  panelMaxWidth,
  panelMode,
  panelReducer,
  savePanelPrefs,
  type PanelAction,
  type PanelState,
} from "./copilot-dock";
import { BREAKPOINTS, viewportBand } from "./viewport";

const action: fc.Arbitrary<PanelAction> = fc.oneof(
  fc.constant<PanelAction>({ type: "open" }),
  fc.constant<PanelAction>({ type: "close" }),
  fc.constant<PanelAction>({ type: "toggle" }),
  fc.record({
    type: fc.constant("resize" as const),
    width: fc.oneof(fc.integer({ min: -2000, max: 4000 }), fc.constant(Number.NaN)),
    viewport: fc.integer({ min: 1280, max: 3840 }),
  }),
  fc.record({
    type: fc.constant("conversation" as const),
    id: fc.oneof(fc.constant(null), fc.uuid()),
  }),
);

// Property 28: Panel mode. For any viewport width, the panel is docked iff
// width >= 1280; toggling, resizing and navigating never drop the thread the
// panel shows (its conversation changes only when the panel itself says so), and
// its width stays between 360px and the most the viewport allows. The record
// context chip joins this state in slice 3i and is covered by this property
// there.
// Validates: Requirements 7.1, 7.3
describe("Property 28: panel mode", () => {
  it("docks iff the viewport is at least 1280px wide, and the dock state only changes by its own actions", () => {
    fc.assert(
      fc.property(
        fc.oneof(fc.integer({ min: 0, max: 5000 }), fc.double({ min: 0, max: 5000, noNaN: true })),
        fc.array(action, { maxLength: 40 }),
        fc.uuid(),
        (width, actions, thread) => {
          expect(panelMode(width) === "docked").toBe(width >= 1280);
          expect(viewportBand(width) === "xl").toBe(width >= BREAKPOINTS.xl);

          let state: PanelState = { open: false, width: PANEL_DEFAULT, conversationId: thread };
          for (const step of actions) {
            const before = state;
            state = panelReducer(state, step);
            // Only a conversation action may change the thread.
            if (step.type !== "conversation")
              expect(state.conversationId).toBe(before.conversationId);
            // Only a resize may change the width; it is always inside the limits.
            if (step.type !== "resize") expect(state.width).toBe(before.width);
            else {
              expect(state.width).toBeGreaterThanOrEqual(PANEL_MIN);
              expect(state.width).toBeLessThanOrEqual(panelMaxWidth(step.viewport));
              expect(Number.isInteger(state.width)).toBe(true);
            }
            // Only open, close and toggle change whether it is open.
            if (!["open", "close", "toggle"].includes(step.type))
              expect(state.open).toBe(before.open);
            if (step.type === "toggle") expect(state.open).toBe(!before.open);
          }
        },
      ),
      { numRuns: 200 },
    );
  });
});

describe("the panel's limits", () => {
  it("never passes 560px, never goes under 360px, and leaves the page room beside the sidebar", () => {
    expect(panelMaxWidth(1280)).toBe(540);
    expect(panelMaxWidth(1600)).toBe(PANEL_MAX);
    expect(panelMaxWidth(900)).toBe(PANEL_MIN);
    expect(clampPanelWidth(100, 1600)).toBe(PANEL_MIN);
    expect(clampPanelWidth(900, 1600)).toBe(PANEL_MAX);
    expect(clampPanelWidth(900, 1280)).toBe(540);
    expect(clampPanelWidth(Number.NaN, 1600)).toBe(PANEL_DEFAULT);
    expect(clampPanelWidth(433.6, 1600)).toBe(434);
  });
});

describe("remembered panel preferences", () => {
  const storeWith = (value: string | null) => ({ getItem: () => value });

  it("restores what was saved and clamps what was tampered with", () => {
    const saved: Record<string, string> = {};
    savePanelPrefs({ open: true, width: 480 }, { setItem: (k, v) => void (saved[k] = v) });
    const [raw] = Object.values(saved);
    expect(loadPanelPrefs(storeWith(raw ?? null))).toEqual({ open: true, width: 480 });
    expect(loadPanelPrefs(storeWith('{"open":true,"width":9000}'))).toEqual({
      open: true,
      width: PANEL_MAX,
    });
    expect(loadPanelPrefs(storeWith('{"open":"yes","width":"wide"}'))).toEqual({
      open: false,
      width: PANEL_DEFAULT,
    });
  });

  it("falls back to the defaults when storage is empty, unreadable or throws", () => {
    expect(loadPanelPrefs(storeWith(null))).toEqual(DEFAULT_PREFS);
    expect(loadPanelPrefs(storeWith("not json"))).toEqual(DEFAULT_PREFS);
    expect(loadPanelPrefs(storeWith("[1]"))).toEqual({ open: false, width: PANEL_DEFAULT });
    expect(
      loadPanelPrefs({
        getItem: () => {
          throw new Error("blocked");
        },
      }),
    ).toEqual(DEFAULT_PREFS);
  });

  it("does not throw when storage refuses a write", () => {
    expect(() =>
      savePanelPrefs(
        { open: true, width: 400 },
        {
          setItem: () => {
            throw new Error("quota");
          },
        },
      ),
    ).not.toThrow();
  });
});

describe("viewport bands", () => {
  it("follow the specification's 640, 768, 1024 and 1280 breakpoints", () => {
    expect([0, 375, 639].map(viewportBand)).toEqual(["base", "base", "base"]);
    expect([640, 767].map(viewportBand)).toEqual(["sm", "sm"]);
    expect([768, 1023].map(viewportBand)).toEqual(["md", "md"]);
    expect([1024, 1279].map(viewportBand)).toEqual(["lg", "lg"]);
    expect([1280, 2560].map(viewportBand)).toEqual(["xl", "xl"]);
  });
});
