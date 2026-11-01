# Local native-device testing

## Requirements

- R1: WHEN the local runtime checks a recorded process on macOS or Linux, THE runtime SHALL recognize supported executable basenames from bare names or absolute paths, including paths with spaces; undecidable identity SHALL NOT prove a live lock stale.
- R2: WHEN another local runtime owns the data directory, THE runtime SHALL refuse a second instance; WHEN the owner has crashed and the same directory has a verified live orphaned postmaster, THE runtime SHALL stop it cleanly before restarting and SHALL preserve persisted sessions and financial history.
- R3: WHEN LAN testing is started, THE gateway SHALL bind one explicitly selected private IPv4 address and SHALL keep the backend and unrestricted session-mint endpoint on loopback.
- R4: WHEN a development app pairs with the Mac, THE gateway SHALL require a single-use code with a five-minute lifetime and bounded attempts before returning the canonical local session; THE gateway SHALL block unrestricted local session, cloud-configuration and unrelated routes over LAN.
- R5: WHEN pairing succeeds, THE native app SHALL persist the token together with its validated local origin in SecureStore and SHALL clear the previous workspace/cache; a failed, stale or interrupted pairing SHALL NOT replace the active session or endpoint.
- R6: WHEN a development session is restored or signed out, THE native app SHALL bind its bearer to the origin in its secure envelope, ignore an edited display preference as an authority source, and prevent a late response or restore from reopening a signed-out session.
- R7: WHEN an authorized request crosses the gateway, THE gateway SHALL preserve canonical tenant/entity/book headers, exact payload bytes, status codes and idempotency keys without financial replay or authentication retries; streaming responses and bounded uploads SHALL remain usable.
- R8: WHILE running a release build, THE native app SHALL NOT expose local pairing or restore a development pairing envelope; tokens and pairing codes SHALL NOT be bundled, committed or logged.
- R9: WHEN native-device acceptance is reported, THE report SHALL distinguish a successful signed build from installation, launch, local-network permission, pairing and observed physical-device API traffic.

- R10: WHEN an iOS development build uses the iOS 27 SDK, THE CNG configuration SHALL enable Expo SDK 57 scene support so the scene owns the window and React Native startup, with development-client URL delivery preserved.

## Constraints

This is development-only connectivity around the existing canonical finance runtime. It introduces no financial routes, writers, identity provider, migration, ledger reset or second query stack. Preserve exact money, immutable financial/audit history, tenancy, authorization, source identity and existing idempotency semantics. No production cutover, public tunnel, permanent login autostart, live cloud inference or Gmail configuration is included. Generated iOS/Android projects remain CNG build outputs and are not committed.
