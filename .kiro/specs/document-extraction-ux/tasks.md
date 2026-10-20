# Implementation tasks

- [ ] Reproduce the supplied document extraction 404 and record the failing surface.
- [ ] Implement durable extraction, PDF/OCR processing, availability errors and source-backed suggestions.
- [ ] Implement shared clients and bill/statement/general-document review across web/native.
- [ ] Implement shared illustrations, icon refinements and accessible feedback states.
- [ ] Repair callback/session recovery and configured-method auth UX.
- [ ] Verify targeted tests, real database/worker behavior, rendered layouts and packaged-build contracts.
- [ ] Rebase/integrate PR #138 and resolve overlapping changes with independent checks.

## Progress log

### 2026-10-20

- Reproduced `Could not load live data (404).` by invoking extraction on the owner-supplied browser document. Metadata loads successfully and identifies a BANK_STATEMENT; the previous screen incorrectly rendered a supplier-bill form.
- Source audit found the media extraction route absent without the `ocr` feature, PDFs explicitly rejected and raw-text-only manual extraction. Runtime build identity of the protected development adapter is not inferred from repository state.
- Implementation and verification are in progress; unchecked items are not acceptance evidence.
