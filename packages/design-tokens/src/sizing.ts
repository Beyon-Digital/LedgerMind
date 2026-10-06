/** Component sizing — design_version 2.0.1 (px heights). Primary actions and
 * icon buttons are 48px; inputs measure 52px in the component masters. */
export const sizing = {
  /** Compact secondary controls (menus, dense expert tables). */
  controlSm: 32,
  /** Secondary controls where 48 would dominate. */
  controlMd: 40,
  /** Primary controls — buttons, icon buttons. */
  controlLg: 48,
  /** Text input height (field molecule). */
  input: 52,
  /** Wide desktop sidebar. */
  sidebar: 232,
  /** Tablet/medium rail. */
  rail: 88,
  /** Bottom navigation height (content; safe-area inset added at render). */
  bottomNav: 64,
  /** Context/top bar. */
  topbar: 64,
} as const;

export type SizingToken = keyof typeof sizing;
