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

## 2026-05-18 - Custom Dropdown Accessibility
**Learning:** Custom dropdown components often lack proper ARIA roles and attributes (like `role="menu"`, `role="menuitem"`, `aria-expanded`), making them difficult to navigate for screen reader users. Additionally, keyboard focus indicators are frequently missing.
**Action:** When implementing custom dropdowns, always include standard ARIA attributes for menus and ensure keyboard focus is visibly indicated on all interactive elements.
