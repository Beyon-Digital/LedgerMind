## 2025-04-25 - Dynamic Tooltips for Disabled States
**Learning:** For disabled icon buttons, simply adding an aria-label isn't enough context for sighted users who don't know why a button is suddenly unclickable. Utilizing a dynamic `title` attribute based on the disabled state (e.g. changing "Remove line item" to "At least one line item is required") significantly reduces frustration without cluttering the UI.
**Action:** Always provide explanatory tooltips or titles for disabled states on icon-only buttons, explaining *why* the action is blocked.
