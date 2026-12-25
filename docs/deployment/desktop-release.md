# Desktop app: what a release needs

What the app does on its own is in [`apps/desktop/README.md`](../../apps/desktop/README.md).
This page lists what only the owner can supply, and what is still to be wired once
it exists. Nothing here has been published.

## What the owner supplies

| What | Why | Where it goes |
|---|---|---|
| The link `ledgermind://auth/callback` registered as a redirect of the sign-in client the desktop app uses | Without it the sign-in service refuses the request, and signing in for LedgerMind AI fails | the sign-in service's client list |
| `LEDGERMIND_AUTH_ISSUER_URL`, `LEDGERMIND_AUTH_CLIENT_ID`, `LEDGERMIND_AUTH_AUDIENCE` | An installed app has no environment of its own; without these it offers no sign-in. They are public values, not secrets | variables of the release build; the environment at launch still wins |
| Apple Developer ID certificate, its password and signing identity | Without them macOS warns at first launch, and asks again for the keychain after every update, because each ad-hoc build looks like another app | `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` |
| Apple ID, app-specific password and team ID | Notarization | `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` |
| A Windows code-signing certificate or signing service | Without it SmartScreen warns. The workflow has no step for it yet | to be decided with the certificate |
| An update key pair | The app installs only updates signed with it. Lose the private half and no installed app can be updated again | public half: `plugins.updater.pubkey` in `tauri.conf.json`; private half and its password: `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` |
| An https address that answers with the newest version | Where the app looks | `plugins.updater.endpoints` in `tauri.conf.json` |

The update key is made with the command line tool the repository already has. Run it
outside the repository, and keep the private file out of it:

```bash
npx tauri signer generate -w ~/ledgermind-update.key
```

## Updates are off until then

`tauri.conf.json` holds `REPLACE_WITH_UPDATE_PUBLIC_KEY` and an address under
`updates.invalid`. While either is there the app never looks for updates and has no
menu item for it (`src/update.rs`).

Once the key and the address exist, a release also has to:

1. build with `bundle.createUpdaterArtifacts` set to `true`. It is not on now, because a
   build without the private key would then fail;
2. publish the update archives and their `.sig` files beside the installers
   (`scripts/desktop-artifacts.mjs` accepts exactly the seven installers today);
3. write the answer the address gives, with the version, and for each platform the
   archive's address and signature.

An update is offered, never forced. It is downloaded and its signature checked first;
then the books are closed properly, the update installed and the app opened again. It
waits for a backup or a restore to finish.

## Checking the shell without building seven installers

`desktop-ci.yml` compiles the shell only while it builds every installer, on four
machines. The shell's own tests (`src/*.rs`) are run by no workflow. A proposal, not
made here:

- give `desktop-ci.yml` a `workflow_dispatch` input `scope` with `shell` and `all`
  (default `all`, so pushes, pull requests and releases stay as they are);
- with `shell`, skip `bundle` and run one new job on `ubuntu-22.04`: the Linux packages
  `bundle` already installs, `npm ci`, `npm -w @finops/desktop run build:agent-ui`,
  empty stand-ins for the files the bundle names (`binaries/*-x86_64-unknown-linux-gnu`,
  `web/index.html`, `agent-host/agent-host.mjs`), then

  ```bash
  cargo clippy --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
  ```

  ```bash
  cargo test --locked --manifest-path apps/desktop/src-tauri/Cargo.toml
  ```

That proves the shell on Linux. The parts written for macOS and Windows (window
handling, the keychain's own back ends, the console flags) are still proven only by
`bundle` on those machines. The local runtime's changes are covered by
`rust-release.yml` with `suite=clippy` and `suite=core`, except `embedded.rs` and the
`ledgermind-local` program, which need the `local` feature that only the desktop build
turns on.

The round trip of a backup is tested here against PostgreSQL 16 with a stand-in for the
runtime. The bundled PostgreSQL 18 and the real runtime are best proven in
`scripts/smoke-desktop-runtime.mjs`, which already boots them: back up its temporary
database, restore the file into a second folder, and compare.
