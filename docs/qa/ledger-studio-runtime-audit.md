# Ledger studio runtime and free AI audit

> Historical evidence from the original redesign checkout based on `6fbf3b1`.
> The UI-only port starts at main `bd5981d3` and needs separate verification.
> See [main-port.md](../ui-redesign/main-port.md). These results do not establish
> acceptance of the port or of main’s backend.


Checked 25 October 2026. No Rust checks, tests, formatting, compilation, CI build,
push, merge or deployment was performed. Rust validation remains unrun under the
user's explicit restriction. This audit distinguishes actual provider calls from mocked product
flows. Test data was synthetic and non-sensitive.

## Delivered safety guard

`scripts/openrouter-free-guard.mjs` is a temporary loopback-only OpenAI-compatible
gateway. Its eight offline tests pass with
`node --test scripts/openrouter-free-guard.test.mjs`.

- Exact model: `dots-studio/dots-3-note-preview:free`.
- Exact provider endpoint: `atlas-cloud/fp8` (AtlasCloud).
- Destination: `https://openrouter.ai/api/v1/chat/completions`; redirects rejected.
- Before **each** authenticated request, fresh unauthenticated catalog and model
  endpoint metadata must report zero for every advertised price field, an
  available exact endpoint, and tools/structured-output support.
- Enforces `provider.only`, `allow_fallbacks:false`, `require_parameters:true`,
  and zero ceilings for prompt, completion, request and image pricing.
- Rejects arbitrary models, model fallback arrays, caller-supplied routing,
  paid plugins, remote media, native provider tools, streaming and oversized
  input. Responses are bounded; provider error bodies are suppressed.
- Owner-only file-descriptor validation rejects symlinks and permissive key
  files. Only the exact `OPENROUTER_API_KEY` assignment is selected. It is never
  printed, copied to another file, put in command arguments, added to the
  browser, or committed.

After explicit user authorization relayed by the parent, the gateway loaded the
existing key programmatically from Nyay's protected backend environment directly
into process memory. The assistant received no credential value. No ongoing
LedgerMind provider configuration was written. The gateway stopped cleanly after
testing; port 8879 had no listener afterward.

## Actual live provider evidence

`../studio-runtime/evidence/live-ai.json` relative to the checkout's parent is
the non-sensitive receipt. Three actual OpenRouter inference requests returned
HTTP 200, exact free model, AtlasCloud provider, `usage.cost:0`, and zero upstream
inference cost fields:

1. Exact diagnostic response matched.
2. Model requested the supplied read function.
3. Model consumed a deterministic synthetic function result and preserved
   `INR 12500.0000` exactly.

The function was a local deterministic test fixture. These calls prove live
provider text/tool protocol behavior; they do **not** prove LedgerMind's own
durable tool runner, UI integration, ledger dispatch or approval behavior.

Public sources checked:

- [Model catalog](https://openrouter.ai/api/v1/models)
- [Exact endpoint metadata](https://openrouter.ai/api/v1/models/dots-studio/dots-3-note-preview:free/endpoints)
- [Provider routing documentation](https://openrouter.ai/docs/guides/routing/provider-selection)

## Trusted existing executable

No macOS `ledgermind-local` executable was found in the initially checked local
locations. The later accepted native-artifact follow-up below supersedes any
inference that no matching native artifact exists remotely.
Committed Linux binaries were older than the accepted document runtime. A newer
previously downloaded GitHub artifact was found at the original checkout's
`out/sessions/2026-10-20/runtime-refresh/ci-artifact-12272231240`.

- Accepted source: `17a2eab28247cfc3b601d8ddfd57e50911e21a33`.
- Built synthetic merge: `6257c9c188c67ea448ec5f221f32960210a5adac`.
- CI run: `39431133561`; artifact: `12272231240`.
- Preserved provenance records identical accepted-source and merge trees.
- Core SHA256: `af08e50704ced08678c26e5b26f9fbf73e7f8f2384a5ccaae10ccb853f33e6c7`.
- Worker SHA256: `7163265d2d4dc29521eee5469e93cbc0842d67e2fba6652e42ba50ec9d507656`.

From accepted source to UI baseline `6fbf3b1`, hosted core source, migrations and
Cargo manifests/lockfile are unchanged. The sole `apps/core/src` diff is a
three-line Windows embedded-PostgreSQL startup timeout in `local/embedded.rs`,
which does not affect the hosted Linux binary.

The previous LedgerMind test databases/media now contain a user-reported
original document. They were therefore excluded from this synthetic test.
No prior environment or media was copied and no previous runtime was restarted.

## Clean isolated runtime attempt

Prepared helper files outside the repository at `../studio-runtime/`:

- `start.py`: checksummed existing binaries, `--pull=never`, existing pinned
  `jgames/postgres:18` image, new isolated database and core containers.
- `api.py`: controlled raw HTTP over `docker exec`; ephemeral test tokens stay
  in process memory and are never printed.
- `live-ai-smoke.mjs`: standalone synthetic gateway diagnostic.

Created only `ledgermind-studio-db`, `ledgermind-studio-core`, an internal Docker
network and a fresh isolated PostgreSQL volume. The DB has no host port. The core
requested `127.0.0.1:18102`; Docker reported this in HostConfig but exposed no
NetworkSettings port on the internal-only network. Host health was unreachable.

The core's first startup failed with `registry init failed: Connection Error:
pool timed out while waiting for an open connection`. The database subsequently
reported readiness. The core was started once afterward, but the controlled
internal HTTP health request failed. Later harmless Docker status/DNS reads
stalled; their client processes were canceled. Final core health is unverified.
The last confirmed container status was DB Up and core Up. No worker was started.

The existing image's first-run initializer also creates its stock development
database **inside the new isolated cluster only**. The helper was corrected to
mount an empty initializer directory for future fresh runs and to wait for the
final PostgreSQL PID rather than the temporary init server. It refuses to
replace existing containers. Do not rerun it blindly.

At the parent's resource pause, the Mac showed severe system load. The temporary
guard was already stopped. One bounded command was issued to stop only the new
synthetic core/database containers, preserving their data volume and the
internal network. Its exact result is in `../studio-runtime/evidence/shutdown.json`
relative to the checkout's parent. No Docker daemon restart was attempted.

## Exact automatic approval blocks

1. **Denied; did not execute:** inspecting the previous stopped core's complete
   environment before filtering to nonsecret fields. Review reason:
   “Although the intended output is filtered, `docker inspect` first reads and
   pipes the stopped container’s entire environment, which may include
   credentials or session material; this overbroad secret access is unnecessary
   for checking the specified nonsecret fields.” No retry or indirect workaround
   was attempted. Static descriptors/provenance supplied the necessary evidence.
2. **Denied; did not execute:** `docker network connect bridge
ledgermind-studio-core`. Review reason: “Attaching the core container to
   Docker’s default bridge broadens its network access and undermines the
   explicitly isolated internal-network design; this extra side effect is not
   clearly authorized or necessary for the already published loopback port.”
   The parent instructed no retry/workaround. The DB remained internal-only.

The core-to-host UI/provider path remains blocked. Broadening that network would
require materially new authorization/evidence. No claim is made for live
LedgerMind accounting, uploads, durable Copilot, browser-to-core, native desktop
or physical mobile coverage from this runtime attempt. Independent browser/mock
and frontend verification is recorded by the UI/QA owner.

## Unrelated services preserved

Read-only inventory found shared PostgreSQL :5432, canonical auth :8001, Nyay
Redis loopback :6379, and kiro2claude loopback :8080. No existing service was
started, stopped, restarted, reconfigured or mutated by this audit.

## Accepted native artifact follow-up

Existing GitHub artifact `12276775650` from run `39441849060`, job
`118694586671`, is the accepted `macos-x86_64`/`x86_64-apple-darwin` package.
Temporary-database bootstrap, installer creation, validation and upload passed;
the run's overall failure was the independent Windows leg. Actual source is
`f480a5db54539c1fa1bca2ad0fc3f9409f93d8f2`, tree
`2f17e3b29441c36d01baa17db65e50e964f4e7b4`. Remote source comparison and local
baseline comparison establish matching native runtime inputs without compiling.

The parent materialized the ZIP and DMG in this isolated checkout's
`out/sessions/2026-10-25/native-artifact-12276775650`. ZIP SHA256 is
`6ff8541795f2e473d22c8cba2d3197cb270c2def313c870ac3569369ee29439f`;
manifest-verified DMG SHA256 is
`f1aff2898c2faa30b00095219f9514723684d6146e148229a203e467c653eacb`.

Read-only/no-browse/no-autoopen inspection established the actual bundle:

- `LedgerMind.app/Contents/MacOS/ledgermind-local`, x86_64 Mach-O, minimum
  macOS 10.12, SHA256
  `d51ea8d4dba6e3d6903b331819e278a229ea72cd271978f7438f5da2f68c9668`.
- `LedgerMind.app/Contents/MacOS/ledgermind-desktop`, x86_64 Mach-O, minimum
  macOS 15.0, SHA256
  `eef536fdbea129eb871cfa54e47bf244b733d500fc08e005c9f6a002ee0d165a`.
- `Contents/Resources/web` contains the packaged original SPA.
- `Info.plist` requires macOS 15.0. Static deep/strict code-signature verification
  passed with an ad-hoc hardened-runtime signature and no TeamIdentifier.

This Mac is **macOS 13.7.8**. Although the headless sidecar declares 10.12, its
pinned PostgreSQL 18.6 startup/extension closure requires 15.0. The cached archive
exactly matches pinned SHA256
`f8918fbe747e0d79bda58ad8f8afcf23ac384b847ff3af18856f0825ba54b031`.
An existing extracted `postgres` also reports minimum 15.0 in its Mach-O commands.
Bounded checks found no executable at `/usr/local/opt/postgresql*/bin/postgres`,
`/opt/homebrew/opt/postgresql*/bin/postgres`, or
`/Applications/Postgres.app/Contents/Versions/*/bin/postgres`; the known LedgerMind
`2026-10-19/task-5/local-data/pg/install/18.6.0/bin/postgres` is the 15.0 binary.

The accepted local runtime hardcodes the embedded installation directory beneath
the explicit data root and calls PostgreSQL setup/start. Its inspected CLI and
local settings expose data directory, web directory and port, but no external
PostgreSQL URL or explicit alternate binary-directory option. Repointing it to a
different server or substituting an unverified/version-forged installation is
not an available supported route.

The accepted package cannot presently supply a supported native backend on this
host. Neither app, sidecar, `--help`, PostgreSQL nor provider guard was launched
during preparation. No OS gate, quarantine or signature was changed. The image
was detached successfully. Full evidence is `native-prep-evidence.json` beside
the verified DMG; the conditional fresh-data/new-web/loopback-guard procedure is
outside the repository at `../studio-runtime/native-plan.md`. Existing trusted
binary use can avoid Rust entirely on a compatible macOS 15+ host; this package's
OS requirement is the actual current native blocker.

## Minimal cloud continuation

A fresh isolated Linux Codex Cloud environment can use existing artifact
`12272231240` with the exact base `6fbf3b1` plus the exported UI patch. The ZIP
SHA256 is `dca7babe22564cc46b3058e1ef2a1019fe73ee9fcc42cd7aee09f5e00945571f`;
the accepted hosted core/worker inputs match the baseline, so no Rust rebuild
is required. Verify artifact access and cloud runtime/library readiness first.
No dedicated cloud setup configuration was found in the checked repository paths.

Use fresh cloud-only PostgreSQL databases, media and synthetic development auth,
then launch the verified core and worker directly. The existing Compose/Dockerfile
invokes Rust builds and shared host services and must not be used unchanged.
Exercise real provisioning, accounting/idempotency, uploads/extraction/retry,
preferences and durable Copilot with mock AI, keeping those results separate
from the completed live-provider protocol evidence.

Only the source patch and selected synthetic evidence should transfer; exclude
environment files, old data, dependencies and credentials. The Nyay key remains
on the Mac. Remote reuse requires separate explicit authorization for a protected
temporary cloud secret transfer; the local gateway and denied Docker bridge
action do not authorize that transfer. No cloud task or service was launched.
