# ADR-0017: A visual, rewarding LedgerMind

Status: accepted by the owner, 9 December 2026. Amends ADR-0012 and ADR-0013.

## Context

The apps were mostly text and tables. The owner wants accounting and tax work to be
visual, enjoyable and worth coming back to through the day.

## Decision

- **Charts before words.** Money screens lead with a picture: a trend, a split or a
  ring. Words label it; paragraphs that explain it are removed.
- **A "Today" ring on Home.** It fills as the things that need the person are
  cleared. Closing it is celebrated.
- **A streak** counts days in a row the ring was closed. It is kept on the device.
- Peaks on Home may be larger and bouncier than elsewhere (`lively`, `celebrate`).

## Bolder, 9 December 2026

The owner found the first pass lame. On the phone:

- **Our own icons.** A two-tone set drawn for LedgerMind replaces the platform's
  symbols and the shared glyphs, tab bar included.
- **A colour per area** (`areas` in design tokens), used as gradients on icon tiles,
  the Today hero and Home's four figure tiles. This replaces ADR-0012's single
  accent and no-gradient rules for these surfaces; forms, tables and text stay as
  they were.

- **One corner for cards.** Every card, panel and card-like row uses
  `radius.card` (24), on the phone and on the web, where dialogs use it too
  (`rounded-card`, `--lm-radius-card`). This replaces ADR-0013's 8 and 12 for
  cards; segmented tab bars follow the cards. Buttons and inputs use `radius.control` (24,
  a pill at their usual height; multi-line boxes use 16); menus and menu rows keep
  theirs.

## Limits that stay

- Money figures never count up or tween. Chart marks may grow into place.
- Every number comes from the server. Nothing is estimated, invented or padded, and a
  read that has not loaded is never counted as done.
- No points, badges, countdown pressure, shaming copy or nagging for a broken streak.
- Forms, the journal, tables, settings and anything destructive stay plain.
- Reduced motion shows the finished picture. Colour is never the only signal.
- No glow, and status is never colour alone.
