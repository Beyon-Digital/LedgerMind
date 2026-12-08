# ADR-0013: Expressive motion and feedback

Date: 7 December 2026.
Status: accepted by owner direction (session of 7 December 2026); implementation in progress.
Amends: the Motion and States rules adopted in [ADR-0012](0012-shared-design-system-migration.md). Everything else in ADR-0012 stays in force.

## Context

The shared specification asks for calm: 120 to 200ms ease-out, no bounce, no hover scale, spinners only inside buttons. The result is consistent but static. About fifteen write flows close a dialog with no confirmation; every completion page (bill approved, payment sent, invoice issued, bank matched, period closed) is a static card; the native app has no motion, no haptics and no reduced-motion handling at all. The owner asked for more feedback and motion, applied the same way on web and mobile.

## Decision

1. **One motion vocabulary**, defined once in `@finops/design-tokens` and read by web (CSS custom properties, `linear()` easings) and native (Reanimated spring configs).

   | Preset | Feel | Overshoot | Use |
   |---|---|---|---|
   | `snappy` | critically damped | none | menus, tabs, list reflow, row exits |
   | `smooth` | critically damped, heavier | none | dialogs, drawers, toasts |
   | `lively` | light spring | about 3 to 4% | press release, toggles, inline success mark |
   | `celebrate` | spring | about 8% | the success mark on a completion page, nothing else |

2. **Effects stay quick.** Colour, opacity and blur keep 120 to 200ms ease-out with no overshoot. Only spatial change (position, scale, size, shape) uses a spring, and a spring may take up to about 400ms to settle.
3. **Now allowed:** a press scale on controls (0.96) and rows (0.99) released with `lively`; a pulse on skeletons; a pending loop inside a button; a drawn check on success; a row tint then collapse when an item leaves a list; haptics on native.
4. **Still banned:** parallax, hover lift, hover scale, looping decoration, gradients, glow, illustrations, and bounce (`lively` or `celebrate`) on errors, destructive actions, or any step before a money-moving action has succeeded.
5. **Money never animates.** Figures are not counted up or tweened. `ExactAmount` and `format_money` output are static.
6. **Peaks are rationed.** At most one or two expressive moments per screen: a decision, a completion, or the screen's primary action. Tables, forms, reports, the journal and settings stay calm.
7. **Feedback ladder.** A change that stays on the page gets a toast (success and information only) or the button's own success state. A change that ends a flow gets a completion page with a success mark and one next action. Errors stay inline with a recovery action, never a toast. Status is never carried by colour alone.
8. **Reduced motion** replaces every spatial spring with a short fade or an instant change and keeps the meaning (icon, text, tint). On native it also silences nothing else: haptics follow the system setting separately.
9. **Native follows the spec's geometry.** Native radii move to 8 and 12 to match web; hard-coded radii in `@finops/ui-native` are replaced by tokens.

## Consequences

- `docs/ui-spec.md` and ADR-0012 motion limits are superseded by this ADR where they conflict; the practical guide is [`docs/design/motion-and-feedback.md`](../../design/motion-and-feedback.md).
- The global reduced-motion override in `apps/web/src/studio.css` stays: with reduced motion every animation and transition is instant, so the new primitives need no extra rules and meaning survives through icon, text and tint.
- A toast primitive (Radix Toast) is added to `@finops/ui/primitives`; mutations opt in with `meta.success`.
- `expo-haptics` is added to `apps/mobile`.
- Visual regression baselines for completion pages, buttons and dialogs change.

## Not authorised by this ADR

No change to money rendering, audit, approval policy or any API. The AI write gate, floor operations and approvals are unchanged; this ADR only changes how their outcomes are shown.
