## 2024-04-26 - Copilot Panel Accessibility & Interaction
**Learning:** Icon-only buttons for critical actions (like Send and Close) require both visual feedback (disabled states, loading spinners) and semantic descriptions (ARIA labels) to be fully usable.
**Action:** Always add `aria-label` to buttons containing only icons, and ensure async actions have explicit disabled and loading states.
## 2026-04-27 - Icon-only buttons lack context and keyboard focus
**Learning:** Icon-only buttons inside forms (like the Trash2 delete button) without aria-labels or strong focus indicators are inaccessible to screen readers and keyboard navigators.
**Action:** Consistently add `aria-label`, `title`, and robust `focus-visible` ring styling to all icon-only buttons to improve accessibility and usability.
