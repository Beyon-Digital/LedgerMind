# Proposed SECURITY policy (for controller placement)

> **Placement note:** this file is a proposal. The controller will place it at
> the repository root as `SECURITY.md` (the conventional location GitHub
> surfaces under "Security"). See `../proposals/R02/registration.md`.
>
> Everything below is written to be valid **once the project has a contact
> channel** — the reporting address is an explicit placeholder the owner must
> fill in before publication (see open questions).

---

# Security Policy

## Supported versions

LedgerMind is pre-1.0 and currently versioned per-release, not per-branch.
Until versioned releases exist, security fixes are applied to `main` (and the
`finance-os/integration` integration branch during the Finance OS program)
with no backport guarantee.

| Version | Supported |
|---|---|
| `main` (latest) | Yes |
| Tagged releases (`desktop-v*`, future core tags) | Latest tag only |
| Older commits / forks | No |

## Reporting a vulnerability

**Do not open a public issue for security reports.**

- Email: `__OWNER_SECURITY_CONTACT__` *(placeholder — owner must supply a
  monitored address or enable GitHub private vulnerability reporting before
  this file is published)*
- If GitHub private vulnerability reporting is enabled for the repository,
  reports may alternatively be filed via **Security → Advisories → Report a
  vulnerability**.

Please include: affected component/route, reproduction or proof-of-concept,
impact (what a reporter believes an attacker can do), and whether tenant
data, money correctness, or authentication is involved.

**Response targets:** acknowledgement within 3 business days; triage
(accepted / needs-info / declined with reasoning) within 14 days. Fix and
disclosure timelines are set with the reporter per severity.

## Scope — what counts as a security issue here

This codebase handles **financial records and multi-tenant data**. Reports
are especially valuable for:

- **Tenant isolation**: cross-tenant reads/writes, `search_path` or
  schema-routing bypass, BOLA on `/api/v1/*`, `/graphql`, `/ws/chat`, `/mcp`.
- **AuthN/AuthZ**: JWT/JWKS verification, scope gates
  (`ledger:*`, `tax:*`, `media:*`, `copilot:*`), workspace membership,
  invitation tokens, `/dev/token` dev-auth behavior beyond its stated gates
  (`CORE_DEV_AUTH=1` **and** no `AUTH_SERVICE_ISSUER_URL`).
- **Money correctness as a security property**: float/rounding paths that
  bypass the exact-`Decimal`/Monetary_String rule, audit/command-gate
  bypasses, posting without `BOOK_JOURNAL_ENTRY` scope.
- **AI copilot boundaries**: copilot code writing ledger tables directly,
  tool invocation without `TOOL_INVOKED` audit, approval claims forged or
  widened, prompt-driven scope escalation.
- **Secrets/config**: committed credentials, DSN/secret leakage in logs,
  readiness responses, or error bodies.
- **Media vault**: path traversal in `MEDIA_STORAGE_ROOT` local mode,
  unauthorized upload/download/extract, SAS/URL signing weaknesses.

Out of scope: vulnerabilities in third-party dependencies without a
demonstrated exploit path through LedgerMind; social engineering; issues
requiring already-accepted dangerous configuration (e.g. intentionally
enabling `CORE_DEV_AUTH` in a shared deployment is a deployment
misconfiguration, though we still want to hear about misleading docs).

## Secure configuration notes for reporters and operators

- `CORE_DEV_AUTH=1` mints full-scope tokens via `POST /dev/token`; it is
  refused when `AUTH_SERVICE_ISSUER_URL` is configured. Never expose it on a
  shared deployment.
- All secrets are environment-only (`JWT_SIGNING_SECRET`, `GLOBAL_CATALOG_*`,
  `TENANT_POOL_*`, `AZURE_*`, `REDIS_URL`, `AZURE_OPENAI_*`). The repo must
  never contain real values — report any found.
- `GET /health` is intentionally unauthenticated (liveness); readiness is a
  separate authenticated concern (handoff §19.3).

## Disclosure

Coordinated disclosure: the reporter is credited (unless anonymity is
requested) once a fix ships. We ask reporters to allow reasonable time for a
fix before public disclosure, particularly for issues affecting self-hosted
operators who must apply upgrades themselves.
