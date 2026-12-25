# Desktop app: what a release needs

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
| An https address for update information | our hosting | No automatic updates |
| A yes to the first release, `desktop-v0.1.0`, once the code is on `main` | the owner | Nothing is published |

Only the first two are needed for a release that works. The rest remove warnings and
turn updates on.

### Where each goes

| Value | Name |
|---|---|
| Sign-in | variables of the release build: `LEDGERMIND_AUTH_ISSUER_URL`, `LEDGERMIND_AUTH_CLIENT_ID`, `LEDGERMIND_AUTH_AUDIENCE`. `desktop-ci.yml` does not pass them to the build yet. The environment at launch still wins |
| Apple certificate | secrets `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` |
| Apple notarization | secrets `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` |
| Windows certificate | the workflow has no step for it yet; it depends on the provider |
| Update key | public half in `plugins.updater.pubkey` of `tauri.conf.json`; secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, which the workflow does not pass on yet |
| Update address | `plugins.updater.endpoints` of `tauri.conf.json` |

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

## Checking the Rust without building seven installers

A manual run of `desktop-ci.yml` takes a `scope`. `all`, the default, is what pushes,
pull requests and releases always run. `shell` runs one Linux job and no other:

```bash
gh workflow run desktop-ci.yml --ref <branch> -f scope=shell
```

It checks the formatting, lints the shell, runs the shell's own tests, which no other
workflow does, and compiles `ledgermind-local` and `ledgermind-mcp` with the `local`
feature, which `rust-release.yml` never turns on. A failure in one part does not hide
the next. It packages nothing: the files the bundle names are empty stand-ins.

What it cannot show:

- the parts written for macOS and Windows (window handling, the keychain's own back
  ends, the console flags): only `bundle` compiles those;
- the unit tests inside `local/embedded.rs`, which no workflow runs. The rest of
  `src/local` is tested by `rust-release.yml` with `suite=core`;
- a real backup. The round trip is tested in `apps/desktop/books/test` against any
  PostgreSQL on the `PATH`, with a stand-in for the runtime. The bundled PostgreSQL 18
  and the real runtime are best proven in `scripts/smoke-desktop-runtime.mjs`, which
  already boots them: back up its temporary database, restore the file into a second
  folder, and compare.
