## 2024-04-26 - Copilot Panel Accessibility & Interaction
**Learning:** Icon-only buttons for critical actions (like Send and Close) require both visual feedback (disabled states, loading spinners) and semantic descriptions (ARIA labels) to be fully usable.
**Action:** Always add `aria-label` to buttons containing only icons, and ensure async actions have explicit disabled and loading states.
## 2026-04-27 - Icon-only buttons lack context and keyboard focus
**Learning:** Icon-only buttons inside forms (like the Trash2 delete button) without aria-labels or strong focus indicators are inaccessible to screen readers and keyboard navigators.
**Action:** Consistently add `aria-label`, `title`, and robust `focus-visible` ring styling to all icon-only buttons to improve accessibility and usability.
## 2024-05-18 - Async Action Feedback Clarity
**Learning:** Relying purely on text changes (e.g., "Sign In" to "Signing In...") and disabled states for asynchronous submit buttons doesn't provide enough immediate visual cue that a background request is in progress, occasionally confusing users on slower connections.
**Action:** Consistently add a spinning loader icon (like `Loader2` from `lucide-react` with `animate-spin`) alongside text updates for all major form submission buttons to enhance visibility of system status.
