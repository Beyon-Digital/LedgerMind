# Local device-testing tasks

- [x] Correct macOS/Linux executable identity checks and retain conservative ownership/orphan handling.
- [x] Add three process-identity regression tests and pass strict local Clippy plus a locked backend build.
- [x] Rehearse duplicate-owner rejection and real orphan recovery on the separate synthetic database; verify old-token validity, unchanged draft digest and graceful shutdown.
- [x] Add the explicit private-interface LAN gateway, one-time pairing, blocked local control routes, streaming/size limits and safe traffic counters.
- [x] Pass ten gateway contract/integrity tests.
- [x] Add development-only native pairing, static public environment configuration, secure endpoint/session persistence and cache/session fencing.
- [x] Pass the full mobile suite (104 tests), mobile lint and TypeScript checks.
- [x] Prepare the CNG iOS project and complete a signed Debug build for the provisioned physical phone.
- [ ] Install and launch that build on the physical phone.
- [ ] Complete local-network permission handling and one-time pairing on the phone.
- [ ] Observe successful physical-device LAN API reads and verify the expected workspace appears.
- [ ] Verify native session restoration and sign-out/re-pair behavior interactively on the phone.
- [ ] Prepare and validate native desktop apps after the requested iOS testing flow.

## Progress log

2026-11-01: The earlier tool-owned server stopped after its chat session and left PostgreSQL behind. Startup exposed a macOS identity bug: full executable paths were compared with bare-name prefixes, so a live orphan could be mistaken for a reused PID. The shared basename fix and three regression tests passed. The isolated recovery rehearsal passed duplicate-owner refusal, verified live-orphan first-relaunch recovery, pre-restart token validity, unchanged saved-draft digest and graceful PostgreSQL/marker shutdown. Strict local all-target Clippy and locked backend build passed. The saved runtime is managed independently of the chat at loopback port 8481.

2026-11-01: Added the development LAN gateway on the chosen private IPv4 interface/port 8483, keeping the canonical backend on loopback. Pairing uses an expiring single-use code in a private ignored file; `SIGUSR1` rotates it. Ten gateway tests passed, including canonical authorization/error/byte preservation and no financial replay. Native development pairing and configuration/session-race tests were added; all 104 mobile tests, lint and TypeScript checks passed. Metro is configured for LAN port 8081.

2026-11-01: The signed native iOS Debug build succeeded for the provisioned physical phone. Installation and physical pairing were still pending when this checkpoint was written. A successful build does not prove device interaction or LAN API traffic. No raw credentials, pairing codes, device/team identifiers or owner financial records are included in this specification. Cloud AI/Gmail remain unconfigured; native desktop work is deferred until the requested iOS flow.
