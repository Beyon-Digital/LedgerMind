## 2024-04-26 - Copilot Panel Accessibility & Interaction
**Learning:** Icon-only buttons for critical actions (like Send and Close) require both visual feedback (disabled states, loading spinners) and semantic descriptions (ARIA labels) to be fully usable.
**Action:** Always add `aria-label` to buttons containing only icons, and ensure async actions have explicit disabled and loading states.
## 2026-04-27 - Icon-only buttons lack context and keyboard focus
**Learning:** Icon-only buttons inside forms (like the Trash2 delete button) without aria-labels or strong focus indicators are inaccessible to screen readers and keyboard navigators.
**Action:** Consistently add `aria-label`, `title`, and robust `focus-visible` ring styling to all icon-only buttons to improve accessibility and usability.
## 2024-04-28 - Dynamic Grid Input Accessibility
**Learning:** Inputs within dynamic grids or tabular layouts that rely on visually distinct column headers often lack direct `<label>` element associations, breaking context for screen reader users on a row-by-row basis.
**Action:** When explicit `<label>` elements are omitted for visual layout reasons in repeated elements, always construct dynamic `aria-label` attributes (e.g., `aria-label={"Account code for line " + (index + 1)}`) to maintain semantic association for each input.
