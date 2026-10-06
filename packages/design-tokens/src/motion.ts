/**
 * Motion tokens — handoff §7 guidance: 150ms control feedback, ~220ms
 * navigation. `prefers-reduced-motion` collapses these to `instant` at the
 * consumer layer.
 */
export const motion = {
  duration: {
    instant: 0,
    fast: 100,
    /** Control feedback (press/hover transitions). */
    control: 150,
    /** Navigation/screen transitions. */
    navigation: 220,
    slow: 240,
    drawer: 280,
  },
  easing: {
    standard: "cubic-bezier(0.2, 0, 0, 1)",
    enter: "cubic-bezier(0, 0, 0.2, 1)",
    exit: "cubic-bezier(0.4, 0, 1, 1)",
  },
} as const;
