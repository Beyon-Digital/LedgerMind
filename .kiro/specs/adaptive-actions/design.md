# Adaptive actions

Decided with the owner on 2026-12-01: the buttons offered on hub screens and the
Copilot starter prompts follow the person and their books instead of a fixed
list. Learning happens in the browser, from the data screens already load.

## Approaches considered

- **Browser learns (chosen).** No server change. Starts fresh on each device and
  does not read the server's command history.
- Server read over command history and permissions. Follows the person across
  devices; needs a migration and a server rebuild.
- A scheduled model run picks actions. Costs tokens, needs a provider, hard to
  test.

## Behaviour

- `lib/adaptive/facts.ts` reads whole-number counts from successful queries.
- `lib/adaptive/store.ts` keeps, per workspace in local storage, those counts and
  the screens visited (record ids removed), with the screen each came from.
  Sign-out removes all of it. No names, amounts or document contents are kept.
- `lib/adaptive/rank.ts` scores each action from the data plus habit (how often
  and how recently, weekday, day of month, what usually follows this screen).
  There is no fixed number: whatever reaches the bar shows, the rest sits under
  "More", and with nothing relevant there is no row.
- Habits are read when a screen opens, so buttons do not move because of a tap.

## Limits

- An action only opens a screen or Copilot's add menu. Nothing suggested saves,
  approves, pays or sends; AI writes stay behind the gate.
- Forms, reviews, payment steps and record pages suggest nothing.
- Actions the capability report says the person may not run are left out.
- Web only. The native app is not covered.
