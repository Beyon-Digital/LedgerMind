# Trying the whole product on one Mac

A real server, worker and database, the web app, the phone app and the operator
screens, with invented data. No Rust is compiled here: GitHub builds the servers.
Everything is in `scripts/live-stack/`; what it generates is in the ignored
`out/live-stack/`. Screens below are as of commit `d32d3605`.

## Start

1. Build the servers on GitHub. This runs one job, with no tests, and cannot publish:

   ```bash
   gh workflow run rust-release.yml --ref <branch> -f suite=binaries
   ```

2. Download them (about 100 MB) and hand them to the stack. The branch must be the one that was built.

   ```bash
   gh run download <run-id> --dir out/live-stack/download
   ```

   ```bash
   node scripts/live-stack/live.mjs binaries out/live-stack/download
   ```

3. Once per Mac, make the small runtime image. It downloads Debian (about 50 MB).

   ```bash
   node scripts/live-stack/live.mjs image
   ```

4. Start, fill and check:

   ```bash
   node scripts/live-stack/live.mjs up
   ```

   ```bash
   node scripts/live-stack/live.mjs seed
   ```

   ```bash
   node scripts/live-stack/live.mjs check
   ```

   `check` may say the worker has not read a workspace yet: wait a minute and repeat.

5. Serve the web app and operator screens from this checkout (Ctrl-C stops them). It needs `npm ci` to have been run.

   ```bash
   node scripts/live-stack/live.mjs web
   ```

`up` and `seed` are safe to repeat. For newer servers: `binaries` with the new
folder, then `stop`, then `up`.

| Address | What |
|---|---|
| `http://localhost:18444` | web app |
| `http://localhost:18445` | operator screens |
| `http://127.0.0.1:18442` | stand-in sign-in |
| `http://127.0.0.1:18443` | recorded mail |
| `http://localhost:18441` | API |

Use `localhost`, not `0.0.0.0`: the browser only allows sign-in on `localhost` or https.

### Stop and remove

```bash
node scripts/live-stack/live.mjs stop
```

```bash
node scripts/live-stack/live.mjs remove --yes
```

`remove` deletes this stack's containers, volumes, settings and recorded mail, and
nothing else. The binaries stay in `out/live-stack/bin`, the image in Docker.

### What it can and cannot reach

- Its own compose project (`ledgermind-live`), volumes and database. It never names the developer stack's database, so both can run at once. All ports are on 127.0.0.1, except the phone relay's (18446) while it runs.
- Keys and passwords are made once in `out/live-stack/*.env` (readable by you only) and never printed. Losing them makes sealed data unreadable, so remove the stack instead of deleting them.
- The sign-in page has no passwords. Only this stack trusts it.

### On Apple silicon

The servers are x86-64 programs and Docker translates them (Rosetta or QEMU). The
database, Redis and stand-ins are native. With October's servers the API was up in
about 3 seconds using 60 MB. Expect heavy computing to be slowest: reading text from
scanned pages, making many PDFs, creating a workspace. Do not judge speed here.
If the servers crash oddly, turn on "Use Rosetta" in Docker Desktop's settings.

## Sign in with a real auth service

The stand-in is the default. To use a real service, register two public PKCE clients
there, both of type native: one that returns to `http://localhost:18444/auth/callback`
and one that returns to `app.ledgermind.mobile:/`. Give both the scopes in
`apps/mobile/src/lib/auth.ts` and an audience only this stack uses, then:

```bash
node scripts/live-stack/live.mjs sign-in <https issuer> <audience> <web client> <phone client>
```

Run `up` and `web` again and rebuild the phone app. People sign in with their own
accounts and start without a workspace: the sample firms belong to the invented
people, and `seed`, `check`, `call` and the operator screens need the stand-in
(`sign-in stand-in` goes back).

## People

Sign in as one of these. To change person, sign out, or use a private window.

| Person | Is | Sees |
|---|---|---|
| Asha Verma | partner; owns Juniper Lane and Harbour and Finch | all three clients |
| Rohan Pillai | manager; does the books | all three clients |
| Meera Iyer | staff; enters data | Saffron Street and Juniper Lane |
| Dev Kapoor | the client: owns Saffron Street Foods (India) | only that workspace |
| Olive Grant | platform operator, after `live.mjs operator` | operator screens |
| Someone new | a new person each time | onboarding |

Each workspace has a chart with two added accounts, opening balances, invoices (one
overdue, one paid, one draft), bills (one draft), a bank account and a committed
statement. Saffron Street also has two approved payments in a draft payment run.

## Phone

Needs a development build of the app already in the simulator (`docs/mobile/release.md`).
Start its bundler against this stack, from `apps/mobile`:

```bash
EXPO_PUBLIC_API_BASE_URL=http://localhost:18441 EXPO_PUBLIC_AUTH_ISSUER_URL=http://127.0.0.1:18442 EXPO_PUBLIC_AUTH_CLIENT_ID=ledgermind-mobile-live EXPO_PUBLIC_AUTH_AUDIENCE=ledgermind-live npx expo start --dev-client --clear
```

### A real iPhone

The stack's own ports stay on this Mac. A relay lets a phone on the same Wi-Fi in,
and answers only to a long random key that the build puts in the app. Install that
build on your own phone only: whoever has it can sign in as anybody in the stack.
The relay prints one line for each request (never the key). When the app says
"Couldn’t open your workspace" and no line appears, the phone cannot reach this Mac:
check it is on the same Wi-Fi, and that Settings, Apps, LedgerMind has Local Network
on.

```bash
node scripts/live-stack/live.mjs phone
```

Build and sign with your Apple team, from the repository's root, after
`npx expo prebuild -p ios` in `apps/mobile`. Turn `EXUpdatesEnabled` off in the
generated `Expo.plist` while `app.json` has no Expo project:

```bash
node scripts/live-stack/live.mjs phone-build xcodebuild -workspace apps/mobile/ios/LedgerMind.xcworkspace -scheme LedgerMind -configuration Release -destination generic/platform=iOS -derivedDataPath out/live-stack/ios-build -allowProvisioningUpdates DEVELOPMENT_TEAM=<team> build
```

```bash
xcrun devicectl device install app --device <device> out/live-stack/ios-build/Build/Products/Release-iphoneos/LedgerMind.app
```

`remove --yes` deletes the key, so the app has to be built again after it.

## Walkthrough

Do these in order. "Phone" says what to try there. A row marked **API** has no screen yet.

### The firm

| Feature | Do | You should see |
|---|---|---|
| Sign-in and first run | Sign in as Someone new, create a workspace | Currency and year start follow the country; you land on Home |
| Clients | Asha: Clients | Three clients with overdue totals in their own currencies, never added together. Phone: More, Clients |
| Staff see less | Meera: Clients | Two clients, no Harbour and Finch |
| Firm inbox | Rohan: Clients, inbox icon | Items named by client; opening one switches workspace. Phone: same icon |
| Team links | Asha: Clients, team icon, new link; open it as Someone new | They join in the chosen role; the link does not work twice |
| Client's control | Dev: Settings, Team, accounting firms; lower the highest role to Data entry | Rohan can no longer issue in Saffron Street. Put it back |
| Templates | Asha: Clients, templates icon; save one from Juniper Lane, apply it to Harbour and Finch | A preview first, then the accounts appear in the chart |
| Setup | Rohan: Accounting, Setup | Chart and opening balances ticked. Phone: open steps under Needs you |

### Selling

| Feature | Do | You should see |
|---|---|---|
| Finish a draft | Sales, Invoices, open the draft, issue it | It gets a number; receivables rise |
| Send | On an issued invoice, Send | "Queued", then sent within a few seconds; the message is at `:18443` with a link |
| Customer page | Open that link in a private window | The invoice without signing in, two decimals, a PDF. Turn the link off: it closes |
| Reminders | Sales, Reminders: turn on a policy | Overdue invoices get a recorded email. "Stop reminders" on the page is respected |
| Recurring | Sales, Recurring invoices, new, starting today | The worker drafts it |
| Orders and stock | Saffron Street: Items, add one with stock; Sales orders, new, deliver, invoice | Stock falls on delivery, once |
| On the phone | Open an issued invoice, Send or PDF | The sheet names the address and the amount |

### Buying and paying

| Feature | Do | You should see |
|---|---|---|
| Finish a bill | Purchases, Bills, open the draft | Meera can submit; Rohan posts it |
| Second person | Rohan: Pay bills, prepare the courier's bill in Saffron Street, try to approve it | Refused: he prepared it. Dev can approve |
| Payment run | Rohan: Payment runs, open the draft, export, download | Count and total asked first; an ISO 20022 file. The books do not move yet |
| Confirm from the bank | Import a statement with a matching debit, Banking, To review | "Confirm payment" is offered; now the bill is paid |
| Read a document | Purchases, Documents, add a PDF or photo | Text and suggested fields; slow here. Phone: scan or pick a file |

### Bank

| Feature | Do | You should see |
|---|---|---|
| Review | Banking, To review | The customer's payment matched to its receipt; the fee, taxi and unknown lines waiting. Phone: Banking, Review |
| Rules | Banking, Rules: "contains FEE" to Bank charges; preview, apply | Only the matching line is entered. Pause it: it stops |
| Another statement | Banking, Accounts, import a CSV, OFX, MT940 or CAMT.053 file; import it twice | The second time adds nothing. Phone: Banking, Import |

### Tax (Saffron Street)

| Feature | Do | You should see |
|---|---|---|
| Turn on GST | Dev: Settings, Tax; add an invented GSTIN with valid check digits | GST appears on new invoices and bills |
| Credit not claimed | Enter a bill with GST and no reason | It says the GST will be a cost and lets you claim it. Phone: same |
| Files for the portals | Issue a GST invoice to a customer with a GSTIN; e-invoice and e-way bill file | A file downloads, or it says in words what is missing |
| TDS and TCS, returns | Tax | Drafts from the books |

### Reports and closing

| Feature | Do | You should see |
|---|---|---|
| Reports | Reports: trial balance, profit and loss, aging, statements; export | The screen, CSV and PDF agree |
| Close | Accounting, Close books: close last month | Entering into it is refused, with a way forward |
| Cash flow, budgets | **API**: `packages/api-client/src/{reports,budgets}.ts` | |

### Controls (as the owner)

| Feature | Do | You should see |
|---|---|---|
| Own roles, duty conflicts | Dev: Settings, Data and API: a role with prepare and approve | It is listed as a conflict |
| Export | Same tab: export the whole workspace | Ready after the worker's next pass; bank numbers and secrets are not in it |
| API key | Create a read-only key, then call any read with it | Works; a write is refused; past 120 a minute it answers 429 |
| Audit log | Settings, Audit log | What you just did, by name |

### AI

The model is the built-in mock, which has no answers, so a question ends in an error
that should read clearly and post nothing. This checks everything around the model.

| Feature | Do | You should see |
|---|---|---|
| Autonomy | Settings, AI: "Review everything" | It is the default; changing it is the owner's |
| Requests and credits | Settings, AI, Requests | Requests that were made, and who opened them |
| Prices, plans, usage | `live.mjs operator`, then sign in at `:18445` as Olive | AI providers with prices for each model, usage, plans, audit |

For real answers, an operator can add a provider under AI providers. That sends what
is asked, with books data, to that provider, and may cost money: the owner's decision.

### Moving a client in

**API.** The steps and shapes are in [client-migration.md](client-migration.md). It
needs a workspace without opening balances, and the three samples have theirs: make
one as Dev in the web app first, then send requests as him:

```bash
node scripts/live-stack/live.mjs call client "<its name>" GET /api/v2/finance/imports/formats
```

```bash
node scripts/live-stack/live.mjs call client "<its name>" POST /api/v1/media @/path/to/export.xml
```

## What cannot be tried here

| Not here | Why | What stands in |
|---|---|---|
| Real email, bounces | nothing is sent | recorded mail at `:18443` |
| Email-in | needs a real mailbox | its Settings tab is hidden |
| The real sign-in service, codes, passkeys | another service | a page with no passwords |
| Bank upload and settlement | needs a bank | the file, checked against our own subset of the schema |
| GST, e-invoice and e-way bill portals | need a registered business | the files |
| Webhooks arriving | addresses on this Mac are refused on purpose | the delivery list shows the refusal |
| Subscriptions and payment | the billing service is not part of this | operator plans, without charging |
| Answers from an AI, moderation checks | the mock has none | the error path |
| Push notifications | not built | none |
| Speed | translated servers | none |

## When something is wrong

```bash
node scripts/live-stack/live.mjs logs worker
```

- **"No server binaries yet"** or **"The image is not on this computer"**: steps 2 and 3.
- **The API did not answer**: `logs core`. A `configuration error` names the setting.
- **A port is in use**: something else has 18441 to 18445; `lsof -nP -iTCP:18441` says what.
- **`seed` stopped**: it names the person, the request and the refusal. Fix the cause and run it again; it goes on from there.
- **Asked to sign in again**: the stack was removed and made new; sign in once more.
