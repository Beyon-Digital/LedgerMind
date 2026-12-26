# Requirements: enterprise controls

What a larger business asks for before it trusts its books to a service: roles
that match its people, a check that no one person holds both keys, its own data
as files, and a way for its other systems to connect. Everything here belongs to
one workspace and is run by its owner.

## 1. Custom roles

1. A workspace owner SHALL be able to define a role as a name and a set of the existing capabilities.
2. WHEN a role is defined or changed, the system SHALL refuse a capability the owner does not hold, an unknown capability, and `organization:manage`.
3. Capabilities SHALL be decided at one point, `finance/authorization/resolve.rs`, for built-in roles, custom roles and API keys alike.
4. The system SHALL leave the built-in roles as they are.
5. WHEN a custom role changes, the change SHALL apply to everybody who holds it, in the same transaction, and end authorization claims made under the old one.
6. IF a role is held by somebody, THEN the system SHALL refuse to archive it. IF a membership names a role that is not active, THEN it SHALL hold no capability.
7. WHERE a person holds a workspace through an accounting firm, a custom role SHALL be allowed only when every capability it gives is among those of the firm's highest role, both when it is assigned and when the role later changes.
8. Only an owner SHALL manage people, roles, keys, webhooks and exports, whatever capabilities a custom role has.

## 2. Duty conflicts

1. The system SHALL list everybody whose access lets one person: create and approve a bill; prepare and approve a payment; approve and release a payment; or change a vendor's bank details and release a payment to it.
2. Each conflict SHALL be given with its reason in words and the capabilities behind it.
3. Owners and holders of `audit:read` SHALL be able to read the report.

## 3. Exports

1. An owner SHALL be able to ask for the audit log of a period, or for the whole workspace, as files.
2. The whole workspace SHALL hold every table of the books exactly as stored, taken at one moment, the uploaded documents, and the audit log.
3. The system SHALL leave out secrets, sealed text and redacted documents, and SHALL say in the export what was left out.
4. The worker SHALL prepare the files. A stopped worker SHALL NOT lose or repeat a part.
5. Asking for an export and downloading a file SHALL each be written to the workspace's audit log, before the file is given out.
6. Files SHALL be removed after seven days.
7. Text a spreadsheet would run as a formula SHALL be written so that it does not, in a way that gives back the stored value exactly, and the manifest SHALL say how. Amounts SHALL be written as stored.

## 4. API keys

1. An owner SHALL be able to create a key with a name, a set of capabilities and an expiry of at most 365 days. The key SHALL be shown once and only its hash stored.
2. A key SHALL NOT be given `organization:manage`, `entity:manage`, `policy:manage`, `bill:approve`, `payment:approve` or `payment:release`.
3. An API key SHALL NOT do a floor operation, decide an approval, or do anything an AI call is never allowed to do, whatever its capabilities.
4. IF an operation names no capability, THEN a key SHALL be refused it.
5. A key SHALL work only for the commands and reads of `/api/v2/finance`, in its own workspace, and SHALL stop working when it expires or is revoked.
6. The owner SHALL see when each key was last used.
7. WHEN a key asks more often than its rate, the system SHALL refuse it, say so, and tell it how long to wait.

## 5. Webhooks

1. An owner SHALL be able to have events sent to an https address on the public internet, and to no other.
2. An event SHALL be queued in the same transaction as the command that caused it, and SHALL name what changed by id only, never amounts, names or account numbers.
3. Each request SHALL be signed with HMAC-SHA256 over its time and body, with a secret shown once and stored sealed.
4. WHEN a delivery fails, the system SHALL try again with growing waits, eight times in all, and then keep it as undelivered for the owner to see and send again.
5. Every attempt SHALL be kept with its time, answer and error for 30 days.
6. An owner SHALL be able to pause, resume, change, test and remove an address.
7. A slow address SHALL NOT delay the worker, another workspace, or more than its share of its own workspace's events.
