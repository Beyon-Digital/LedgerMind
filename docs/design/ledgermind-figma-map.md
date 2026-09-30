# LedgerMind Figma → Code Map

Design source of truth for the LedgerMind UI rebuild (web + mobile).

- **File**: https://www.figma.com/design/DP0CH4zvzzH3VJvG1DorFI (file key `DP0CH4zvzzH3VJvG1DorFI`)
- **Cached**: 2026-09-30 against baseline commit `70a67d8d301576cd7e706ae011e1b8495008859a`
- **Local cache**: `.cache/figma/ledgermind/` (gitignored) — `manifest.json`, `variables.json`, `structure.json`, `components*.json`, `icons.json`, `context/*.tsx` (generated specs), `screenshots/*.png` (58 parity references)

## Pages

| Page ID | Name | Contents |
|---|---|---|
| `0:1` | 00 Cover | Cover frame `10:2` |
| `1:2` | 01 Foundations | Specimen `1:109` — semantic color, type scale, principles |
| `1:3` | 02 Atoms | Atom component sets + `Icon/*` components |
| `1:4` | 03 Molecules | Molecule components |
| `1:5` | 04 Organisms | Organism components |
| `1:6` | 05 Screens · Light | 8 desktop screens @1440×1200 |
| `1:7` | 06 Screens · Dark | 8 desktop screens @1440×1200 |
| `1:8` | 07 UX Flows & Notes | Accounting references `10:23` |
| `24:2` | 08 Responsive · Mobile Components | 10 `Mobile*` components @390 baseline |
| `25:2` | 09 Screens · Mobile Light | 17 mobile screens @390×844 (incl. drawer-open) |
| `25:5588` | 10 Screens · Mobile Dark | 17 mobile screens @390×844 (incl. drawer-open) |

## Tokens → `packages/design-tokens`

Figma variable collections map 1:1 onto `@finops/design-tokens` exports:

| Collection | Export | Notes |
|---|---|---|
| `Primitives` | `primitives` | `neutral/0–950`, `violet/50–700`, `blue`, `green`, `amber`, `red` scales |
| `Color` (Light/Dark modes) | `themes.light` / `themes.dark` | `bg/*`, `surface/*`, `text/*`, `border/*`, `accent/*`, `info/*`, `positive/*`, `warning/*`, `danger/*` — each aliases a primitive |
| `Spacing` | `spacing` | 0,1,2,3,4,5,6,8,10,12,16,20,24,32 → 0..64px (2px base) |
| `Radius` | `radius` | none 0, xs 6, sm 8, md 10, lg 12, xl 14, 2xl 18, 3xl 24, full 999 |
| `Sizing` | `sizing` | control-sm 32 / md 36 / lg 40 / xl 44, sidebar 248, topbar 64 |
| (text styles) | `typography` | Inter; 32/40 Bold, 24/32 SemiBold, 18/26 SemiBold, 15/22 SemiBold, 14/20 Regular, 12/18 Regular+Medium, 11/16 Medium +0.11 tracking (overline) |
| (effects) | `elevation` | DROP_SHADOW radii 5/16/22/34/36 → `shadow.sm/md/lg/xl` |

## Component → code mapping

| Figma component (node) | Web (`@finops/ui` / features) | Native (`@finops/ui-native`) |
|---|---|---|
| Button `3:116` (Style×Size×State) | `Button` | `Button` |
| IconButton `3:225` | `IconButton` | `IconButton` |
| Input `3:258` / Select `3:279` | `TextField`, `SearchField`, `Select` | `TextField`, `SearchField`, `Select` |
| Checkbox `3:290` / Switch `3:299` | `Checkbox`, `Switch` | `Checkbox`, `Switch` |
| Badge `3:312` / Avatar `3:325` | `Badge`, `Avatar` | `Badge`, `Avatar` |
| TabItem `3:332` / Divider `3:333` | `TabItem`, `Divider` | `TabItem`, `Divider` |
| NavItem `6:19` | `NavItem` (AppSidebar) | `NavItem` (drawer) |
| MetricCard `6:138`, FilterBar `6:153`, SegmentedControl `6:167`, FormField `6:152` | `MetricCard`, `FilterBar`, `SegmentedControl`, `FormField` | same names |
| TransactionRow `6:222`, InvoiceRow `6:279`, DocumentRow `6:280`, ActivityItem `6:295`, PromptChip `6:303` | row/item molecules | `MobileRecordRow`, activity/document rows |
| AppSidebar `8:13`, TopBar `8:177`, PageHeader `8:4` | `AppSidebar`, `TopBar`, `PageHeader` | `MobileTopBar`, `MobileDrawer`, `MobilePageHeader` |
| KPIGrid `8:195`, CashFlowCard `8:248`, RecentActivityCard `8:284` | overview organisms | `MobileKPIGrid`, `MobileChartCard` |
| TransactionTable `8:383`, InvoiceTable `8:481`, DocumentList `8:732` | table organisms | `MobileRecordList` |
| ReconciliationWorkbench `8:569`, MatchSuggestion `8:557` | banking workbench | record-list adaptation |
| FinancialReport `8:699` | reports organism | reports screens |
| CopilotWorkspace `8:848`, ToolCard `8:813`, ApprovalCard `8:823`, Composer `8:832` | Copilot workspace | `MobileCopilotWorkspace` + same cards |
| Icon/* (26 glyphs, `3:*` + `22:*`) | `packages/icons` → `Icon` atom | same name contract → `Icon` atom |

## Screen → route mapping (mobile = Expo Router; web = same IA)

| Figma screen | Web route | Mobile route |
|---|---|---|
| Overview `/ 9:2, 9:2551, 25:3, 25:5589` | `/app/overview` | `/(app)/overview` |
| Inbox `25:194, 25:5596` | `/app/inbox` | `/(app)/inbox` |
| Messages `25:249, 25:5601` | `/app/messages` | `/(app)/messages` |
| Sales `9:991, 9:2565, 25:304, 25:5606` | `/app/sales/invoices` | `/(app)/sales` |
| Customers `25:361, 25:5612` | `/app/sales/customers` | `/(app)/customers` |
| Expenses/Purchases `9:1324, 9:2572, 25:416, 25:5617` | `/app/purchases/bills` | `/(app)/purchases` |
| Vendors `25:473, 25:5623` | `/app/purchases/vendors` | `/(app)/vendors` |
| Banking `9:556, 9:2559, 25:528, 25:5628` | `/app/banking` | `/(app)/banking` |
| Accounting `9:1560, 9:2578, 25:585, 25:5634` | `/app/accounting` | `/(app)/accounting` |
| Chart of Accounts `25:642, 25:5640` | `/app/accounting` (accounts) | `/(app)/chart-of-accounts` |
| Inventory `25:697, 25:5645` | `/app/inventory` | `/(app)/inventory` |
| Reports `9:1789, 9:2584, 25:721, 25:5650` | `/app/reports` | `/(app)/reports` |
| Documents `9:1951, 9:2590, 25:804, 25:5656` | `/app/documents` | `/(app)/documents` |
| Automations `25:859, 25:5661` | `/app/automations` | `/(app)/automations` |
| Settings `25:914, 25:5666` | `/app/settings` | `/(app)/settings` |
| Copilot `9:2233, 9:2596, 25:969, 25:5671` | `/app/copilot` | `/(app)/copilot` |
| Drawer Open `25:1027, 25:5676` | mobile-web drawer | drawer content |

## Notable deviations from Figma vs. live product

- Desktop Figma sidebar shows a flat 8-item nav (no Inbox/Messages/Customers/Vendors/Inventory/Automations/Copilot entries); the mobile drawer and the handoff route list show the full grouped nav (WORKSPACE / MONEY IN / MONEY OUT / CONTROL). We implement the **grouped nav with all live routes** on both platforms — current route reality wins over the simplified desktop sample.
- Figma "Expenses" ≙ live "Purchases/Bills"; "Sales" ≙ live "Sales/Invoices".
- Figma mock data (₹ amounts, names) is presentation-only; all data stays backend-sourced.
