# Design: native mobile apps

## Expression brief (expressive-design skill)

- Context: finance work on a phone, for owners and accountants; quick checks and decisions.
- Personality: assured, familiar, calm. Baseline: low.
- Peaks: the "+ New" sheet, the Inbox count, approve/reject, completion marks.
- Quiet zones: lists, forms, reports, settings: native grouped lists.
- Levers: platform conventions (large titles, sheets, swipe and context menus, haptics, symbols) and one accent.
- Guardrails: ADR-0013 springs and haptics; reduced motion; largest text size; labels kept.

## Native wrapper layer

`packages/ui-native/src/native/`: wrappers over `@expo/ui`'s universal components, which render SwiftUI on iOS and Jetpack Compose on Android from one tree. A `.ios.tsx` file exists only where iOS needs a modifier (tint, tabular digits). Screens import the wrapper from `@finops/ui-native`, never `@expo/ui` directly.

| Wrapper | Used for |
|---|---|
| `NativeList`, `NativeSection`, `NativeRow` | settings, record lists, detail groups |
| `NativeButton` | primary and secondary actions |
| `NativeToggle`, `NativePicker`, `Segmented` | settings and status tabs |
| `NativeMenu` | row and header actions |
| `NativeSheet` | "+ New", confirmations, short forms |
| `NativeDateField`, `NativeTextField` | forms |
| `NativeProgress` | loading |
| `Symbol` | SF Symbol / Material Symbol by the shared icon name |

`Money`, charts, `ReadableChange` and `CompletionHero` stay custom React Native.

## Navigation

Expo Router native stacks with headers shown (title, header actions as icon buttons with labels). `NativeTabs` for Home, Inbox, New, Copilot, Menu with symbol icons.

## Screens

Files under `apps/mobile/src/screens/<section>/` and routes under `src/app/(app)/`, mirroring web's route table in `apps/web/src/app/nav.ts`. Each reuses `packages/api-client` and `src/lib/query.ts` `workspaceKeys`.
