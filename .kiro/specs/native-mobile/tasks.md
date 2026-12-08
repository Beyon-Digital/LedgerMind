# Tasks: native mobile apps

- [x] 1. ADR-0015 and this spec.
- [x] 2. Native packages, wrapper layer, symbols, native headers and tabs, Android package name.
- [ ] 3. Sales parity.
- [ ] 4. Purchases parity.
- [ ] 5. Items and Contacts parity.
- [ ] 6. Settings, join, recovery and "+ New" parity.
- [ ] 7. Verification: type check, Jest, export for both platforms, iOS Simulator walk-through, Android emulator if available.

## Progress log

- 2026-12-08: spec written; branch `feat/native-mobile`.
- 2026-12-08: foundation in: `@expo/ui` universal wrappers (`packages/ui-native/src/native/`), symbols, native headers and tab stacks, symbol tab icons. Type check, 310 tests and both bundles pass; not yet seen on a device.
