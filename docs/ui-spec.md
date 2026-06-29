# UI/UX Documentation Specification
**Target Aesthetic:** Stripe Dashboard (App) / Stripe Connect (Marketing)
**Component Library:** React / Next.js / Tailwind CSS / Shadcn UI (Customized)
## 1. Core Visual DNA & Typography
 * **Typography:** Use **Inter** for UI text and **JetBrains Mono** or **Geist Mono** for all financial figures, IDs, and code blocks.
 * **Tabular Figures:** All tables, ledgers, and metric cards must enforce font-variant-numeric: tabular-nums;. Decimals must align vertically on the right axis.
 * **Color Scarcity (The Stripe Rule):**
   * Backgrounds: #F7F9FC (App background), #FFFFFF (Card/Surface).
   * Text: #1A1F36 (Primary), #4F566B (Secondary/Labels).
   * Accents: #635BFF (Stripe Blurple) for primary actions and active states.
   * Status indicators are the *only* elements allowed to use semantic colors (Green #00D924, Red #FF2C3C, Yellow #FFB020).
 * **Shadows & Borders:** Eliminate heavy dropshadows. Use crisp, 1px borders (#E3E8EE) for containers. Use soft, diffused shadows (box-shadow: 0 2px 5px rgba(0,0,0,0.05)) only for popovers and sticky headers.
## 2. Application Layout Architecture (The Dashboard)
 * **The Shell:** Fixed left sidebar (240px wide). Fluid main content area. No global page reloads.
 * **Context Switcher:** A dropdown at the absolute top-left of the sidebar to switch between Tenant_ID and CA_Firm_ID contexts instantly.
 * **Global Command Palette (Cmd+K):** Mandatory. Users must be able to search transactions, jump to settings, or initiate a journal entry without using the mouse.
 * **Slideovers over Modals:** For complex data entry (e.g., editing a ledger entry or viewing an OCR invoice), use a right-side Slideover (Drawer). Center-screen modals are strictly for destructive confirmations (e.g., "Delete Account").
## 3. High-Density Ledger Tables (The Workhorse)
 * **Sticky Headers:** Table headers must pin to the top of the viewport when scrolling vertically.
 * **Row Interactions:** Hovering a row reveals inline actions (Edit, Approve, Reject) on the far right.
 * **Bulk Selections:** Selecting multiple rows spawns a floating action bar at the bottom center of the screen (e.g., "3 items selected [Approve All] [Export CSV]").
 * **Pagination vs. Infinite Scroll:** Use cursor-based infinite scroll for raw ledgers to maintain context, but use strict pagination for audited/historical reports.
## 4. The Branding Site (SaaS Landing Page)
 * **Hero Section:** High contrast. Dark mode header transitioning into a mesh gradient background. Large, track-tight typography.
 * **Interactive Bento Grid:** Showcase the OCR, AI routing, and Chat Bridge in a staggered grid. Use CSS animations to simulate the UI working (e.g., a line scanning a receipt, data populating a JSON block).
 * **Code-First Trust:** Include a dark-mode code snippet block showing the developer experience (e.g., how the GraphQL API connects).
