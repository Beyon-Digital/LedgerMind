# ADR-0015: Native OS UI on mobile

Date: 8 December 2026.
Status: accepted by owner direction ("native OS based UI for both iOS and Android"; "Expo + native controls").
Amends: [ADR-0012](0012-shared-design-system-migration.md) for the native apps only.

## Context

The Expo app draws its own controls from `packages/ui-native`, so iOS and Android look identical and neither looks like its platform. Only the bottom tab bar is native. It also lacks about a third of the web screens.

## Decision

1. **One Expo app, platform controls.** iOS uses SwiftUI and Android uses Jetpack Compose through `@expo/ui`. Lists, sections, rows, buttons, toggles, pickers, menus, sheets, date pickers, text fields and progress take the platform's look. Icons are SF Symbols on iOS and Material Symbols on Android. Headers, back gestures and tab bars are the platform's own.
2. **The brand travels as tint and type.** The terracotta accent is the tint on native controls, in light and dark. Native controls keep the system font and metrics; token spacing and type apply to custom content.
3. **What stays custom.** Money figures, charts, readable-change previews and completion marks, because they carry product rules the platform has no control for: money is exact, tabular and never animated; status is never colour alone.
4. **Shared behaviour is unchanged.** Same sections, order and words as web (ADR-0014), same API client, same governed writes. A screen differs by platform only in how its controls look.
5. **Web is unaffected.** ADR-0012 still governs web and desktop.

## Consequences

- Two renderings per wrapped control (`.ios.tsx`, `.android.tsx`) behind one shared props type.
- Native modules need a development build; Expo Go cannot run the app (already true).
- Jest renders the platform-neutral contract; platform appearance is checked on a simulator or emulator.

## Rejected

- **Two native apps (Swift and Kotlin).** Two codebases to hold at parity with web.
- **Keep the shared custom look.** Not what the owner asked for.
