## 2025-04-24 - Accessibility for Custom Toggle Switches
**Learning:** React toggle switches built visually using standard buttons without proper ARIA roles (`role="switch"`) and states (`aria-checked`) fail accessibility checks and keyboard interaction expectations. Keyboard users also need clear `focus-visible` styles to see which element is active without affecting mouse users.
**Action:** Always add `role="switch"` and `aria-checked={boolean}` to custom toggle buttons, and include `focus-visible` ring classes to improve keyboard navigation without compromising visual design.
