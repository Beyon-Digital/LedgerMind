# Requirements: native mobile apps

Decision record: `docs/finance-os/adr/0015-native-mobile-ui.md`. Layout and words: `.kiro/specs/standard-layout/`.

## 1. Platform UI

1.1 On iOS the app SHALL draw lists, sections, buttons, toggles, pickers, menus, sheets, date pickers and text fields with SwiftUI; on Android with Jetpack Compose.
1.2 Icons SHALL be SF Symbols on iOS and Material Symbols on Android.
1.3 Screens SHALL use the platform's navigation header and back gesture; tab roots SHALL use a large title on iOS.
1.4 The accent SHALL be the native tint in light and dark.
1.5 Money SHALL be exact, tabular and never animated; status SHALL never be conveyed by colour alone; every action SHALL keep an accessible label.
1.6 Navigation SHALL be visual: large icons with their labels, no box around each button, and no button that repeats a place already in the bottom bar. A card that sums up a page SHALL open it from its heading rather than from a separate link.

## 2. Parity with web

WHEN a person can see or do something on a web screen THEN the mobile app SHALL offer it, under the same section and name:

2.1 Sales: invoices; quotes (list, new, accept, convert); sales orders (list, detail); payments received; credit notes; projects.
2.2 Purchases: bills (including a manual new bill); expenses; purchase orders (list, detail); payments made; vendor credits; documents.
2.3 Items: items (list, editor); stock; warehouses; turnaround.
2.4 Contacts: all, customers, vendors, with balances; a contact record with summary, transactions and details.
2.5 Settings: team (members, invites, roles); email-in; editable AI settings; business, tax, appearance, audit log; joining from an invite; the recovery screens.
2.6 "+ New": the same groups as web, including the Frequent group. It opens as a system
modal with the "New" title and a Close button. The actions are one list, each row an
icon in its area's colour beside the name.

## 3. Lists

3.1 A list of documents or payments SHALL show summary totals, status tabs, search, and rows that state their status in words.
3.2 Every screen SHALL have loading, error (with retry), empty and refresh states, and SHALL scope its query keys by workspace.

## 4. Safety

4.1 The app SHALL reach the server only through `packages/api-client`, and SHALL hide or refuse actions the person's role cannot do, as web does.
4.2 An irreversible or money action SHALL ask for a one-line confirmation.
