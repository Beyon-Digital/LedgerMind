## 2024-04-26 - Copilot Panel Accessibility & Interaction
**Learning:** Icon-only buttons for critical actions (like Send and Close) require both visual feedback (disabled states, loading spinners) and semantic descriptions (ARIA labels) to be fully usable.
**Action:** Always add `aria-label` to buttons containing only icons, and ensure async actions have explicit disabled and loading states.
## 2026-04-27 - Icon-only buttons lack context and keyboard focus
**Learning:** Icon-only buttons inside forms (like the Trash2 delete button) without aria-labels or strong focus indicators are inaccessible to screen readers and keyboard navigators.
**Action:** Consistently add `aria-label`, `title`, and robust `focus-visible` ring styling to all icon-only buttons to improve accessibility and usability.
## 2024-05-03 - Unintended Form Submissions and Destructive Actions
**Learning:** Destructive actions on icon-only buttons (like deleting a role) without a confirmation step can easily lead to accidental data loss. Furthermore, buttons missing explicit `type="button"` can cause unintended form submissions if they exist within a `<form>` element.
**Action:** Always wrap destructive actions in a confirmation dialog (e.g., `window.confirm`), and ensure all non-submit `<button>` tags include `type="button"`.
## 2026-05-13 - [OrgSettingsPage Accessibility]
**Learning:** Discovered an icon-only edit button (Pencil) in the entity list lacking aria-label, title, type=button, and focus indicators.
**Action:** Add full accessibility attributes and focus indicators to icon-only interactive elements in settings lists.
