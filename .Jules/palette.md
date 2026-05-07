## 2024-04-26 - Copilot Panel Accessibility & Interaction
**Learning:** Icon-only buttons for critical actions (like Send and Close) require both visual feedback (disabled states, loading spinners) and semantic descriptions (ARIA labels) to be fully usable.
**Action:** Always add `aria-label` to buttons containing only icons, and ensure async actions have explicit disabled and loading states.
## 2026-04-27 - Icon-only buttons lack context and keyboard focus
**Learning:** Icon-only buttons inside forms (like the Trash2 delete button) without aria-labels or strong focus indicators are inaccessible to screen readers and keyboard navigators.
**Action:** Consistently add `aria-label`, `title`, and robust `focus-visible` ring styling to all icon-only buttons to improve accessibility and usability.
## 2024-05-03 - Unintended Form Submissions and Destructive Actions
**Learning:** Destructive actions on icon-only buttons (like deleting a role) without a confirmation step can easily lead to accidental data loss. Furthermore, buttons missing explicit `type="button"` can cause unintended form submissions if they exist within a `<form>` element.
**Action:** Always wrap destructive actions in a confirmation dialog (e.g., `window.confirm`), and ensure all non-submit `<button>` tags include `type="button"`.
## 2024-05-18 - Improved floating action button accessibility
**Learning:** Icon-only floating action buttons are heavily used in modern web apps, but are often missing simple UX touches like titles and `type="button"`, causing confusion for screen readers and mouse users alike.
**Action:** Always verify floating action buttons have `type="button"`, a clear `aria-label`, a matching `title` for mouse hover, and explicit focus states like `focus-visible:ring-2` to ensure accessibility across all device types.
