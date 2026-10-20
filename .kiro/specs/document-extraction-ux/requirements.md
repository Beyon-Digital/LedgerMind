# Document extraction and expressive accounting UX

## Requirements

- R1: WHEN an authorized user records a document, THE runtime SHALL enqueue resumable extraction pinned to its tenant, immutable evidence version, checksum and parser/model identity.
- R2: WHEN text PDFs, scanned PDFs or images are processed, THE runtime SHALL preserve page provenance, bound resource use and report unsupported/unavailable processing explicitly, including builds without OCR.
- R3: WHEN AI assistance is enabled, THE interface SHALL disclose external text processing and THE runtime SHALL accept only source-backed advisory suggestions from its configured provider.
- R4: WHEN a user reviews a bill/receipt, THE interface SHALL preserve exact string amounts, editable suggestions, source access and manual edits; confirmation SHALL use canonical commands without automatic posting.
- R5: WHEN a bank statement is reviewed, THE interface SHALL show editable transactions and require confirmation before the canonical banking importer receives them; no supplier bill SHALL be created.
- R6: WHEN extraction is interrupted, retried or resumed, THE interface SHALL retain the source and draft and reuse recoverable command identity.
- R7: THE shared web/native design system SHALL provide coordinated vector illustrations and icons, accessible labels, light/dark roles and reduced-motion behavior.
- R8: WHEN existing auth paths fail or complete, THE interface SHALL provide truthful configured methods, safe return navigation, a single callback exchange and recoverable local/provisioning failures.

## Constraints

Preserve exact money, financial/audit history, canonical command authority, tenant isolation and source IDs. No new identity provider or production email-code service. No second finance runtime or frontend cache. Rust delivery binaries are built in CI.
