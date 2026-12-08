# Motion and feedback guide

Practical rules for ADR-0013. Values come from `@finops/design-tokens` (`motion.spring`, `--motion-*`); never write a duration or easing in a component.

## Pick the feedback

| What happened | Use |
|---|---|
| Saved or changed, user stays on the page | Toast (`toast.success`) or the button's `succeeded` state |
| Flow finished (bill approved, payment sent, invoice issued, bank matched, period closed, workspace ready) | `CompletionHero` with one next action |
| Decision on an AI proposal or a "Needs you" row | Decided state on the card, then the row collapses; toast with Undo where an undo exists |
| Waiting on the server | Button `pending` (width held); skeleton for data that matches the final layout |
| Failed | Inline error with a recovery action. No toast, no motion |
| Nothing here yet | `EmptyState`: one sentence, one action |

Copy: sentence case, specific, no exclamation marks ("Item saved", not "Success!").

## Presets

| Preset | Use | Never on |
|---|---|---|
| `snappy` | menus, tabs, list reflow, row exit | |
| `smooth` | dialog, drawer, toast | |
| `lively` | press release, switch thumb, inline check | errors, destructive confirms |
| `celebrate` | success mark on a completion page | anything else |

The signed-out welcome is the one exception: a first impression, so it may arrive with `lively` springs and keep a slow ambient motion (`motion.ambient`). Its one action is a pill, the only fully rounded button, with an arrow that nudges. Nothing else moves on its own, and with reduced motion it is a still picture.

Effects (colour, opacity) use `--motion-ease-out` at 120 to 200ms.

## Peaks and quiet zones

- Peak: a decision, a completion, the screen's one primary action. One or two per screen.
- Quiet: tables, forms, reports, journal, settings, every money figure. Money is never tweened.

## Reduced motion

| Normal | Reduced |
|---|---|
| Spring translate or scale | 120ms fade or instant |
| Success mark draws and settles | Static check |
| Row tint then collapse | Row removed, toast still shown |
| Skeleton pulse | Static skeleton |
| Toast slides up | Toast fades |
| Native press spring | Opacity change only |

## Checks before finishing a screen

Five-second test, squint test, count the peaks, keyboard path, contrast in both themes, 375px and 1280px, reduced motion emulated.
