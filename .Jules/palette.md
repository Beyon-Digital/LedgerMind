## 2024-04-26 - Copilot Panel Accessibility & Interaction
**Learning:** Icon-only buttons for critical actions (like Send and Close) require both visual feedback (disabled states, loading spinners) and semantic descriptions (ARIA labels) to be fully usable.
**Action:** Always add `aria-label` to buttons containing only icons, and ensure async actions have explicit disabled and loading states.
## 2026-04-27 - Icon-only buttons lack context and keyboard focus
**Learning:** Icon-only buttons inside forms (like the Trash2 delete button) without aria-labels or strong focus indicators are inaccessible to screen readers and keyboard navigators.
**Action:** Consistently add `aria-label`, `title`, and robust `focus-visible` ring styling to all icon-only buttons to improve accessibility and usability.
## 2024-05-03 - Unintended Form Submissions and Destructive Actions
**Learning:** Destructive actions on icon-only buttons (like deleting a role) without a confirmation step can easily lead to accidental data loss. Furthermore, buttons missing explicit `type="button"` can cause unintended form submissions if they exist within a `<form>` element.
**Action:** Always wrap destructive actions in a confirmation dialog (e.g., `window.confirm`), and ensure all non-submit `<button>` tags include `type="button"`.

## 2023-10-27 - Icon-only buttons lacking focus/tooltips
**Learning:** Icon-only buttons (like those in `CopilotPanel`) frequently omit `title` attributes for tooltips and lack explicit keyboard focus indicators (`focus-visible:ring-2`). Without `type="button"`, they also risk triggering unintended form submissions.
**Action:** When adding or auditing icon-only buttons, always ensure they include `aria-label`, `title`, explicit `focus-visible` styling, and `type="button"`.

## 2024-05-18 - Missing ARIA attributes for custom dropdowns
**Learning:** Custom dropdown menus built in the app (like EntitySwitcher and Locale Switcher) consistently lack standard Listbox ARIA roles (`aria-haspopup`, `aria-expanded`, `role="listbox"`, `role="option"`, `aria-selected`) and robust keyboard focus styling (`focus-visible`).
**Action:** When creating new custom select-like dropdowns, apply the Listbox pattern by default to ensure accessibility for screen readers and keyboard users.
