# ADR-0012: Migrate the clients to the shared design specification

Date: 18 November 2026.
Status: accepted by owner direction (planning session of 18 November 2026); implementation pending.
Supersedes: the visual language in [`docs/ui-spec.md`](../../ui-spec.md) and [`docs/ui-redesign/ledger-studio.md`](../../ui-redesign/ledger-studio.md). The information architecture and behavioural requirements in `ui-spec.md` stay in force until the Phase 3 AI-first surface replaces them.
Roadmap: [Phase 1 and 3](../../roadmap/2026-11-ai-run-suite.md).

## Context

The web app follows the repository's Ledger studio design (cool pearl backgrounds, iris accent, Avenir Next and Inter, a custom `@finops/ui` kit, illustrated empty states). The owner's shared specification (`/Users/jai/.agents/DESIGN.md`, applied through the `frontend-design-spec` skill) prescribes warm neutrals, one terracotta accent, shadcn/ui on Radix with Tailwind and Lucide, borders instead of shadows, and no illustrations. The two conflict, and the new admin app uses a third system (Astryx with Lucide).

| Topic | Repository today | Shared spec |
|---|---|---|
| Accent | violet and iris (`#635bff`, `#6250d8`, `#6c63f0`) | one terracotta accent; purple, blue and indigo palettes banned |
| Background | cool pearl | warm neutrals |
| Components | custom `@finops/ui`, hand-rolled Modal, Select and Segmented, 34 custom glyphs | shadcn/ui, Radix, Tailwind, Lucide; never hand-roll dialog, select, tabs, tooltip, popover, toast or combobox |
| Empty states | illustrations required | one sentence and one action, no illustrations |
| Elevation | shadow on the Copilot surface | borders; shadow only on overlays |
| Sidebar | 232px, an icon on every row | 260px, no icon on every row |
| Type | weights such as 550, radii up to 999px | weights 400, 500 and 600 only; radius 8, 12 or full |
| Chat | proposal shown as raw JSON | tool calls collapsed, no raw JSON by default |
| Primary action | "Add document" filled on every page beside the page's own primary | one primary action per view |

## Decision

1. The shared specification governs the web app, and the admin app converges on it. `docs/ui-spec.md` is marked superseded for visual language.
2. **Migrate as screens are rebuilt, not in one pass.** Phase 1 builds the foundation: Tailwind with the token-restricted theme, shadcn/Radix primitives and Lucide in `packages/ui`, the shared tokens in `packages/design-tokens`, and a searchable `EntityPicker`. Each screen is restyled when a phase touches it. Until a screen is touched it keeps the old look; the interim inconsistency is accepted.
3. **Native follows later.** `packages/ui-native` and `apps/mobile` adopt the same palette and type tokens in Phase 3, so the two clients converge before the AI-first surface ships on mobile.
4. **Kept from the repository, because they are product requirements rather than style:** exact money rendered through `format_money` with four decimals and tabular numerals, tenant-scoped query keys, accessible recovery states for uncertain outcomes and locked periods, and human review of AI proposals.
5. **Status is never conveyed by colour alone.** The shared palette has only danger and success, so states such as "needs review" or "held" use text and an icon in the neutral palette, not a new colour.
6. **Quality gate for UI work:** the token check from the spec (`rg -n '#[0-9a-fA-F]{3,8}\b|-\[(#|\d)[^\]]*\]' src --glob '!*.css'` returns nothing), screenshots at 375px and 1280px in light and dark, and the spec checklist.

## Consequences

- `@finops/ui` components are replaced gradually, not deleted wholesale; a component is removed once no screen imports it.
- Visual regression baselines and any screenshot tests tied to the violet theme will change as screens migrate.
- The 34 custom glyphs in `@finops/icons` are replaced by Lucide where an equivalent exists; any finance-specific glyph with no equivalent is raised as an exception rather than kept silently.
- `docs/ux-v2/design-map.json` records a Figma set built on the old tokens. It is not edited by this ADR; its per-screen status fields are stale and are reconciled screen by screen in Phase 1.
- The breakpoint set moves to 640, 768, 1024 and 1280 from the previous 768 and 1200. The docked Copilot panel appears at 1280px and up.

## Not authorised by this ADR

This is a documentation change. It does not change any component, token or screen.
