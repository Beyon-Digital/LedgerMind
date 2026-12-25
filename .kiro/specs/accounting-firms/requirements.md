# Requirements: accounting firms

Decision record: `docs/finance-os/adr/0018-accounting-firms.md`.

Words: a **firm** is an accounting practice. A **client** is a cloud workspace the firm is attached to. **Firm staff** are the firm's people; their firm role is PARTNER, MANAGER or STAFF. A **workspace role** is one of the existing roles a person holds in a client workspace.

## 1. Firms and their people

1.1 A signed-in person SHALL be able to create a firm with a name, and SHALL become its first PARTNER.
1.2 A PARTNER SHALL be able to invite a person to the firm with a single-use link that names a firm role, expires, and can be withdrawn. Only the link's hash SHALL be stored.
1.3 A PARTNER SHALL be able to change a member's firm role and remove a member. The last PARTNER SHALL NOT be removable or demotable.
1.4 WHEN a member is removed from a firm THEN every workspace membership they hold through that firm SHALL end in the same transaction.

## 2. Attaching and ending clients

2.1 A PARTNER or MANAGER SHALL be able to create a single-use client link for the firm.
2.2 WHEN a workspace owner (a person who may manage that workspace) opens a client link THEN the system SHALL show the firm's name and let them attach the firm, choosing the highest workspace role the firm's people may hold. COMPANY_OWNER SHALL NOT be offered.
2.3 A PARTNER or MANAGER SHALL be able to create a client workspace for the firm. The creator SHALL own it as today, the firm SHALL be attached with FINANCE_MANAGER as the highest role, and ownership SHALL pass to the client through the existing owner invite.
2.3.1 WHEN somebody outside the firm becomes an owner of such a workspace THEN, in the same transaction and once, every membership the firm's people hold of their own there SHALL become the firm's, no higher than the highest role; people who have left the firm SHALL lose theirs; and invitations the firm's people had open SHALL be withdrawn.
2.3.2 A workspace its own owner attached a firm to SHALL NOT be changed by this.
2.4 A workspace owner SHALL be able to change the highest role or end the attachment at any time. A PARTNER SHALL be able to end it.
2.5 WHEN an attachment ends THEN every workspace membership held through that firm in that workspace SHALL end in the same transaction, and memberships held any other way SHALL be untouched. API keys made by the people whose access ends SHALL be revoked with it.
2.5.1 The owner SHALL be shown which of the firm's people hold a membership of their own and would remain, and in the member list which firm each person is there through.
2.6 A workspace MAY be attached to more than one firm. A firm SHALL be attached to a workspace at most once at a time.

## 3. Putting staff on clients

3.1 A PARTNER or MANAGER SHALL be able to assign a firm member to an attached client with a workspace role, and to change or remove that assignment.
3.2 An assignment SHALL be refused when its workspace role can do anything the client's highest role cannot. This includes the scopes a custom role adds, and any change of a firm person's access by the owner.
3.3 An assignment SHALL be recorded as an ordinary workspace membership marked with the firm, with that role's default scopes. No other code path SHALL grant access to a client's books.
3.4 WHEN a person already holds a membership in the workspace that does not come from this firm THEN the assignment SHALL be refused and the existing membership SHALL be unchanged.
3.5 WHEN the client lowers the highest role THEN assignments above it SHALL be lowered to it in the same transaction.
3.6 A firm role SHALL NOT by itself grant access to any client's books.

## 4. Seeing clients

4.1 A firm member SHALL be able to list the firm's clients: PARTNER and MANAGER see every attached client, STAFF see the clients they are assigned to.
4.2 For each client the list SHALL show its name, the caller's workspace role if any, and a summary: items needing a person, bank lines awaiting review, overdue receivables and payables (count and total with currency, and the total of each currency when there are several, never converted), close state, the next filing date when the workspace has one, the last activity, and when the summary was taken.
4.3 The summary SHALL hold counts, dates, states and totals only: no names, document numbers or contents of the client's records.
4.4 The summary SHALL be refreshed by the worker for attached workspaces and SHALL be removed when no firm is attached.
4.5 A firm member SHALL be able to read one inbox of items needing a person across the clients they hold a membership in. Each item SHALL name its client, and opening it SHALL switch to that workspace.
4.6 A person who is not a member of a firm SHALL learn nothing about it, including whether it exists.

## 5. Workspaces everywhere

5.1 The list of a person's workspaces SHALL give each one's role, status and attached firm, and SHALL leave out suspended workspaces.
5.2 WHEN a person in more than one workspace calls a finance or Copilot REST route without naming a workspace THEN the system SHALL refuse the call. The GraphQL contract SHALL be unchanged.
5.3 The mobile app SHALL name the active workspace on every scoped request from its first request after a cold start.

## 6. Screens

6.1 Firm members SHALL see "Clients" above Home on web and in Menu on mobile. Other people SHALL NOT see it.
6.2 The client list SHALL offer search, status filters with counts, sort, and pinning, and SHALL state each client's status in words.
6.3 The workspace switcher SHALL offer search and show pinned and recent workspaces first, for everyone.
6.4 Firm screens SHALL follow ADR-0012, 0013, 0014 and 0017: one primary action, actions as icons in the shared header, Back on sub screens, no explanatory text.

## Out of scope

Firm credit pools and billing (platform-operations spec); firm templates for new clients (client onboarding); local workspaces; a client portal without sign-in.

## Properties

- **Property 1 (ceiling):** for any workspace role and any highest role, an assignment succeeds exactly when the role's capability set is contained in the highest role's. Validates 3.2, 3.5.
- **Property 2 (ending is exact):** for any mix of direct and firm memberships in a workspace, after the attachment ends the memberships left are exactly the direct ones and those of other firms. Validates 1.4, 2.5.
- **Property 3 (visibility):** for any firm, members, attachments and assignments, a caller's client list is every attached client for a PARTNER or MANAGER, the assigned clients for STAFF, and nothing for anyone else. Validates 4.1, 4.6.
- **Property 4 (inbox scope):** for any set of memberships, the cross-client inbox returns items only from workspaces where the caller holds an active membership at read time (and the firm is attached and the caller may see the client), each item once and naming its workspace, whatever the page size. Validates 3.6, 4.5.
- **Property 5 (summary is exact):** for any open items in any currencies, things waiting, bank lines and period states in a workspace, the stored summary's counts equal the rows that qualify, each currency's total is the exact sum of what is still open on its overdue items, the single-currency totals are the functional currency's own, and the summary carries no other field. Validates 4.2, 4.3, 4.4.
