/**
 * Motion tokens — the Figma file does not define durations/easings; these are
 * the standard calm-product values used consistently across web + native.
 */
export const motion = {
  duration: {
    instant: 0,
    fast: 100,
    normal: 160,
    slow: 240,
    drawer: 280,
  },
  easing: {
    standard: "cubic-bezier(0.2, 0, 0, 1)",
    enter: "cubic-bezier(0, 0, 0.2, 1)",
    exit: "cubic-bezier(0.4, 0, 1, 1)",
  },
} as const;
