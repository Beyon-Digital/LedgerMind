# Desktop app: what a release needs

Every release carries two apps, built from the same source in the same run:

| | LedgerMind (official) | LedgerMind Community (open source) |
|---|---|---|
| Identifier, and so its data folder and keychain entry | `app.ledgermind.desktop` | `app.ledgermind.community` |
| Sign-in and update values | from the release build's variables | never, even when they are set (`editionBuild` in `scripts/desktop-build.mjs`) |
| `ledgermind://` link | registered | not registered |

`src-tauri/community.conf.json` is the whole difference in configuration. Pull requests
and pushes build the official app only. Locally:

```bash
npm -w @finops/desktop run build -- --edition community
```

What the app does on its own is in [`apps/desktop/README.md`](../../apps/desktop/README.md).
This page lists what only the owner can supply, and what is still to be wired once
it exists. Nothing here has been published.

## What the owner supplies

| Needed | From | Without it |
|---|---|---|
| Register the link `ledgermind://auth/callback` for the desktop sign-in client | our sign-in service | Signing in for LedgerMind AI fails |
| The sign-in address, client ID and audience for the release build (public values) | our sign-in service | The installed app offers no sign-in |
| Apple Developer ID certificate, its password and identity | Apple Developer Program | macOS warns at first launch and asks for the keychain again after each update |
| Apple ID, app-specific password and team ID | the same Apple account | macOS still warns: the app is signed but not notarized |
| A Windows code-signing certificate or signing service | a certificate provider | Windows warns at install |
| An update key pair, with a safe place for the private half and its password | made once, with the command below | No automatic updates. If it is lost later, installed apps can no longer update themselves |
| A yes to the first release, `desktop-v0.1.0`, once the code is on `main` | the owner | Nothing is published |

Only the first two are needed for a release that works. The rest remove warnings and
turn updates on.

### Where each goes

| Value | Name |
|---|---|
| Sign-in | repository variables `LEDGERMIND_AUTH_ISSUER_URL`, `LEDGERMIND_AUTH_CLIENT_ID`, `LEDGERMIND_AUTH_AUDIENCE`. While they are unset the app offers no sign-in. The environment at launch still wins |
| Apple certificate | secrets `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` |
| Apple notarization | secrets `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` |
| Windows certificate | the workflow has no step for it yet; it depends on the provider |
| Update key | public half in the repository variable `DESKTOP_UPDATE_PUBLIC_KEY`; secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` |
| Update address | nothing to supply: `latest.json` on this repository's `desktop-updates` release |

The update key is made with the command line tool the repository already has. Run it
outside the repository, and keep the private file out of it:

```bash
npx tauri signer generate -w ~/ledgermind-update.key
```

## Updates are off until the key exists

`tauri.conf.json` holds `REPLACE_WITH_UPDATE_PUBLIC_KEY` and an address under
`updates.invalid`. While either is there the app never looks for updates and has no
menu item for it (`src/update.rs`). Once both halves of the key are set up, the release
build puts the real values in, signs the update files, and, as its last step, replaces
`latest.json` on the `desktop-updates` release. With one half only, the build stops.

**An app built without the key can never update itself**: its people install the next
version by hand.

An update is offered, never forced. It is downloaded and its signature checked first;
then the books are closed properly, the update installed and the app opened again. It
waits for a backup or a restore to finish.

## Making a release

1. The code is on `main` and its checks are green.
2. Run `desktop-release.yml` with the tag, and `publish` off:

   ```bash
   gh workflow run desktop-release.yml --ref main -f release_tag=desktop-v0.1.0 -f publish=false
   ```

3. Try the installers from the draft on real computers.
4. Publish the draft. With updates set up, also replace `latest.json`
   (`desktop-artifacts.mjs updates`, as the workflow's last step does).

With `publish` on, or by pushing the tag, steps 3 and 4 happen without a person.
Versions before 1.0 are marked as previews. The text of the release is
`docs/releases/desktop.md`.

## Checking the Rust without building seven installers

A manual run of `desktop-ci.yml` takes a `scope`. `all`, the default, is what pushes,
pull requests and releases always run. `shell` runs one Linux job and no other:

```bash
gh workflow run desktop-ci.yml --ref <branch> -f scope=shell
```

`macos-aarch64` builds and proves both apps for Apple silicon alone, for trying them on
a Mac before a release.

`shell` checks the formatting, lints the shell, runs the shell's own tests, which no other
workflow does, and compiles `ledgermind-local` and `ledgermind-mcp` with the `local`
feature, which `rust-release.yml` never turns on. A failure in one part does not hide
the next. It packages nothing: the files the bundle names are empty stand-ins.

What it cannot show:

- the parts written for macOS and Windows (window handling, the keychain's own back
  ends, the console flags): only `bundle` compiles those;
- the unit tests inside `local/embedded.rs`, which no workflow runs. The rest of
  `src/local` is tested by `rust-release.yml` with `suite=core`;
- a real backup. `apps/desktop/books/test` tests the round trip against any PostgreSQL
  on the `PATH`, with a stand-in for the runtime. `scripts/smoke-desktop-runtime.mjs`,
  part of `bundle`, does it on every system with the real runtime, the bundled
  PostgreSQL 18 and the bundled Node: it restores a backup into a second folder and
  asks the same questions of the books there.
