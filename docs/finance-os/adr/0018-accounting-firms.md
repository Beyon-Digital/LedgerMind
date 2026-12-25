# ADR-0018: Accounting firms

Date: 25 December 2026.
Status: accepted by owner direction (session of 25 December 2026); implementation in progress.
Amends: ADR-0014 (the menu gains one entry for firm members). ADR-0002's rule that organisation membership grants no entity access is unchanged.

## Context

The first customer is an accounting firm that keeps books for many client companies. Today every company is its own workspace under its own new organisation. Nothing groups a firm's clients, shows their state in one place, or lets a firm put its staff on a client without one invite link per person per client (ten staff on fifty clients is five hundred links). The workspace switcher has no search. The owner decided that both the firm's staff and the client's own people sign in to a client workspace.

## Decision

1. **A firm is its own thing in the catalog**, beside organisations, never inside them. Consolidation treats one organisation as one corporate group; a firm's clients are not one group.
2. **The client owns its workspace.** A firm is attached to a workspace by the client's owner, who sets the highest role the firm's people may hold there, and either side can end it.
3. **Firm access is ordinary membership.** Putting a firm's person on a client writes the same membership rows an invite does, marked with the firm. The single authorization point (`finance/authorization/resolve.rs`) does not change, and ending the firm's attachment removes every marked row in the same transaction.
4. **No implicit access.** Being a partner in a firm does not open a client's books. A partner or manager assigns people, themselves included.
5. **The firm sees a summary of each client**: counts, dates and totals refreshed by the worker, never record contents. Books are read only through a membership.
6. **Menu:** firm members get "Clients" above Home on web and in Menu on mobile. Nobody else sees it. The workspace switcher gains search for everyone.
7. **Cloud workspaces only.** Local books stay on the person's computer and never appear in a firm's list.

## Consequences

- One person can be on many client workspaces, so every client must send its workspace explicitly. A request without one from a person in several workspaces is refused on the finance and Copilot routes.
- AI credits for firm work (a shared pool) and what a firm pays for are decided in the platform-operations spec, not here.
- Firm templates for new clients belong to client onboarding.
