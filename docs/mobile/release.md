# Releasing the mobile app

`apps/mobile/eas.json` has three profiles. `development` runs against the local
stack. `preview` (internal testing) and `production` (the stores) use the hosted
API. A build of either stops at once while a placeholder is left:

```bash
node apps/mobile/scripts/check-release-config.cjs production
```

## What only the owner can do

### Accounts

- [ ] Expo account or organisation. Fill in `owner`, `extra.eas.projectId` and the
      id in `updates.url` in `app.json` (`REPLACE_WITH_EXPO_OWNER`,
      `REPLACE_WITH_EAS_PROJECT_ID`).
- [ ] Apple Developer Program membership, as the company, and the app record for
      `app.ledgermind.mobile` in App Store Connect.
- [ ] Google Play developer account, as the company, and the app record. New
      accounts may have to run a closed test before a public release.
- [ ] Decide whether `app.ledgermind.mobile` is the final id. It cannot change
      after the first release.

### Sign-in

- [ ] A production OAuth client for the app in the auth service: public, PKCE,
      type native, redirect `app.ledgermind.mobile:/`, with the scopes in
      `apps/mobile/src/lib/auth.ts`. A scope the client lacks breaks sign-in.
- [ ] Fill in `EXPO_PUBLIC_AUTH_ISSUER_URL`, `EXPO_PUBLIC_AUTH_CLIENT_ID` and
      `EXPO_PUBLIC_AUTH_AUDIENCE` for `preview` and `production` in `eas.json`.
      They are public values, not secrets.
- [ ] Confirm `https://api.ledgerminds.site` and `https://app.ledgerminds.site`.

### Signing

- [ ] iOS distribution certificate and provisioning profile (EAS can create and
      keep them).
- [ ] Android upload key (EAS can create and keep it) and Play App Signing.
- [ ] For automatic submission: an App Store Connect API key and a Play service
      account key. Keep both out of the repository.

### Services the app does not have yet

- [ ] Push notifications: not built. They need an APNs key, a Firebase project,
      and a server that sends them.
- [ ] Crash reporting: not built. It needs an account with a provider, and then a
      change to the privacy answers and the manifest.

### Decisions the stores will ask about

- [ ] Account deletion. Both stores ask how a person deletes an account. If one
      can be created from the app, Apple wants deletion inside it.
- [ ] A sign-in for the reviewers, with a sample workspace.
- [ ] The privacy policy has to say that AI prompts and answers are kept.
- [ ] AI credits are not sold in the app. Keep it that way, or use the stores'
      own payment systems.

## Updates over the air

`expo-updates` checks for an update when the app starts and uses it the next
time. `runtimeVersion` is a fingerprint of the native code, so an update reaches
only builds that can run it. JavaScript and pictures can go out this way. A new
native package, permission or icon needs a new build.

## Icon and splash

Both are drawn from the app's own mark:

```bash
node apps/mobile/scripts/generate-app-icons.mjs
```

The desktop app still has an older blue icon.

## Android notes

- Backups are off (`allowBackup`), so records kept on the phone do not go into a
  Google backup.
- `READ_MEDIA_IMAGES` and `SYSTEM_ALERT_WINDOW` are blocked: nothing needs them,
  and Google Play asks an app to justify the first.
- While app lock is on, Android does not allow screenshots of the app.
