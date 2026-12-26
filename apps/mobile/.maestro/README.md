# Maestro flows

They drive a development build against the local stack, or any server with the
development sign-in (`/dev/token`). They read and open screens; none of them
records, approves or posts anything.

```bash
maestro test apps/mobile/.maestro
```

`MAESTRO_APP_ID` names another build of the app; the default is
`app.ledgermind.mobile`. `clients.yaml` needs an account that belongs to an
accounting firm, and `workspaces.yaml` one with seven workspaces or more; leave
them out with `--exclude-tags firm`.
