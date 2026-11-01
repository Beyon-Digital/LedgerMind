# Local device-testing tasks

- [x] Correct macOS/Linux executable identity checks and retain conservative ownership/orphan handling.
- [x] Add three process-identity regression tests and pass strict local Clippy plus a locked backend build.
- [x] Rehearse duplicate-owner rejection and real orphan recovery on the separate synthetic database; verify old-token validity, unchanged draft digest and graceful shutdown.
- [x] Add the explicit private-interface LAN gateway, one-time pairing, blocked local control routes, streaming/size limits and safe traffic counters.
- [x] Pass ten gateway contract/integrity tests.
- [x] Add the canonical membership read needed by native workspace discovery and pass all eleven gateway tests.
- [x] Add development-only native pairing, static public environment configuration, secure endpoint/session persistence and cache/session fencing.
- [x] Pass the full mobile suite (104 tests), mobile lint and TypeScript checks.
- [x] Prepare the CNG iOS project and complete a signed Debug build for the provisioned physical phone.
- [x] Reproduce the pre-JavaScript iOS 27 lifecycle trap and configure the official, exact-pinned Expo scene-support plugin.
- [x] Verify the corrected native launch and pairing screen on the owned simulator.
- [ ] Install and launch that build on the physical phone.
- [ ] Complete local-network permission handling and one-time pairing on the phone.
- [ ] Observe successful physical-device LAN API reads and verify the expected workspace appears.
- [ ] Verify native session restoration and sign-out/re-pair behavior interactively on the phone.
- [ ] Prepare and validate native desktop apps after the requested iOS testing flow.

## Progress log

2026-11-01: The earlier tool-owned server stopped after its chat session and left PostgreSQL behind. Startup exposed a macOS identity bug: full executable paths were compared with bare-name prefixes, so a live orphan could be mistaken for a reused PID. The shared basename fix and three regression tests passed. The isolated recovery rehearsal passed duplicate-owner refusal, verified live-orphan first-relaunch recovery, pre-restart token validity, unchanged saved-draft digest and graceful PostgreSQL/marker shutdown. Strict local all-target Clippy and locked backend build passed. The saved runtime is managed independently of the chat at loopback port 8481.

2026-11-01: Added the development LAN gateway on the chosen private IPv4 interface/port 8483, keeping the canonical backend on loopback. Pairing uses an expiring single-use code in a private ignored file; `SIGUSR1` rotates it. Ten gateway tests passed, including canonical authorization/error/byte preservation and no financial replay. Native development pairing and configuration/session-race tests were added; all 104 mobile tests, lint and TypeScript checks passed. Metro is configured for LAN port 8081.

2026-11-01: The signed native iOS Debug build succeeded for the provisioned physical phone. Installation and physical pairing were still pending when this checkpoint was written. A successful build does not prove device interaction or LAN API traffic. No raw credentials, pairing codes, device/team identifiers or owner financial records are included in this specification. Cloud AI/Gmail remain unconfigured; native desktop work is deferred until the requested iOS flow.

2026-11-01, native launch check: The initial simulator build exited before JavaScript with UIKit's no-scene-lifecycle assertion. Added the official `expo-build-properties` 57.0.22 option `ios.enableSceneSupport=true` while retaining Expo 57.0.26, following [Expo's scene-support guidance](https://docs.expo.dev/versions/v57.0.0/sdk/build-properties/) and [Apple's scene lifecycle documentation](https://developer.apple.com/documentation/uikit/transitioning-to-the-uikit-scene-based-life-cycle). Generated-source checks verify the built-in EXExpoAppSceneDelegate manifest, single-scene configuration, exposed React Native factory and removal of legacy window creation/duplicate startup. Corrected signed physical and simulator builds passed. The owned simulator launched, connected to Metro over the LAN address and rendered LedgerMind's pairing screen. It redeemed a code at the running gateway, but secure-session persistence failed in the unsigned simulator artifact; signing/Keychain diagnosis is pending. Physical installation remains blocked by the developer tunnel even after transport changed to USB; the intended phone has not been replaced with another device.

2026-11-01, workspace discovery: Tracing the native client's initial reads found the retained canonical `GET /auth/tenants` missing from the gateway allowlist. Added only that authenticated read and verified exact response bytes, canonical denial passthrough, required bearer and rejection of other auth methods/routes. All eleven gateway tests passed; the running gateway was restarted with the correction. No backend route or membership writer was added.
