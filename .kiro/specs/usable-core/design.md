# Usable core design

Reuse existing canonical commands and reads; add backend only where the audit found nothing to call. No second writer, client cache or frontend stack. Every new command is registered in `apps/core/src/api/v2/ops.rs`, appears in the capabilities inventory (`api/v2/meta.rs`), runs through the canonical unit of work, and gets a container test.

## Design foundation (requirements 1.x)

Before any screen work, read `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md` and `/Users/jai/.agents/DESIGN.md`. Add Tailwind with the token-restricted theme from the spec (default palette removed so off-token classes cannot compile), shadcn/Radix primitives and Lucide to `packages/ui`, and the shared tokens to `packages/design-tokens`. New primitives live beside the old `@finops/ui` components; a screen switches when it is rebuilt, and an old component is deleted once nothing imports it. `EntityPicker` is a Radix combobox over a typed lookup per entity kind (party by role, item, account, employee), with server-side search and a recent-items list. It returns an identifier to the form and never renders one. Where no search read exists for a kind, the task adds one rather than loading everything client-side.

The shell keeps its current navigation until Phase 3, but drops the competing second primary button ("Add document") on pages that have their own.

## Setup unblockers (requirements 2.x)

Each is a dialog or inline panel over an existing command, shown where the flow stalls, so the user never has to know a settings area exists.

- **Payee records:** from the payment prepare step and from the vendor record. Bank details go to the command once and are shown masked; the backend already keeps only a masked display plus a secret reference.
- **Cash accounts:** `banking.account.open` from the banking and receipt screens. It also needs a ledger account; the dialog offers to create one in the chart in the same step.
- **Close checklist:** a starter template (bank reconciled, receivables and payables reviewed, depreciation posted if assets exist, tax review) rendered as editable rows, saved as a definition revision, then activated. Reopen is a confirm dialog with a required reason.
- **Employees:** a party with the PAYEE role created from the expense claim form's picker.
- **Invites and roles:** first task is discovery. The sign-in identity lives in the shared auth service; if it exposes invitation and role APIs the tenant app calls them, otherwise 2.7 is deferred and the onboarding promise removed.

## Invoices, bills, reports (requirements 3.x to 7.x)

The invoice list adds a status filter that includes DRAFT; the read already returns drafts if asked (to be confirmed against `commercial` reads; if not, add `status` to the list read). Void, correct and cancel-and-replace share one "change this invoice" dialog that states the accounting effect in plain words. Review-before-issue calls the same calculator as issue (`commercial/documents/calc.rs`) through a preview read so totals cannot diverge; if no preview read exists the task adds one that does not persist anything.

PDF: render from the frozen document snapshot, not from live master data, so a reprint after a party edit is identical. Use a server-side renderer already available in the stack if there is one; otherwise a print stylesheet and browser print is the first version, noted as such.

Bank CSV import uses the declared column mapping the backend parser already supports; the 8 KiB limit is a client constant to be replaced by the server's limit, read from the capabilities response if it is exposed, otherwise a documented constant.

Report reads already accept a range; the screen passes it. The book selector must scope the statements or be removed. CSV export is generated client-side from the rows the screen already holds, in the exact four-decimal strings, never through a float.

## Backend fills (requirements 8.x)

- **Open fiscal year:** a command `core.fiscal_year.open` creating a year and its periods, reusing the calendar helper in `finance/context/calendar.rs` (today called only at provisioning). Validates continuity with the previous year per book.
- **Year-end close:** a command that builds the closing journal from income and expense balances to retained earnings and posts through `journal.post`, so book, period and approval checks apply. The retained-earnings account must be mapped; the command fails with a specific error if it is not.
- **Default policy set:** seeded in `identity/seed.rs` through the same code `workflow.policy.upsert_set` uses, with default effect review-required and no rules, then activated. A one-off idempotent backfill covers existing tenants and is run from the bootstrap path. The first task is a container test proving a preview can be approved and executed under this set, because today nothing creates one and the engine defaults to deny.
- **Projects list read:** `projects/list_projects`, paged, tenant-scoped.

## Honesty fixes (requirements 9.x, 10.x, 11.x)

AI memory: the audit found `agent.memory.record` exists but the run loop does not use it, so there is nothing to forget yet. The simplest truthful change is to remove the button and the "No private preferences stored" line until Phase 2 introduces memory. Not-found handling is a catch-all route. The Copilot "no model" state reads the effective provider settings (`effective_lm_settings`) and shows a message when the provider is mock or unset. Tasks and Home rows link to the record and call the existing accept or reject endpoints; after action the row leaves the list and the query keys for the affected domain are invalidated.

## Testing

- Each new command: a container test for the success path, an idempotent replay, a stale-version or conflicting case, a denied-capability case and tenant isolation. New tables only through new migrations; the golden fixtures are not edited.
- Each screen: component tests for every state (loading, empty, error, success, permission denied), plus the shared spec's screenshot review at 375px and 1280px, light and dark.
- End-to-end scenario: new workspace, open a bank account, import a statement, register a payee, pay a bill, close the month, open the next fiscal year.
