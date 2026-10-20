# Design

The media surface always exposes extraction and capability discovery. Finance OS owns durable extraction start/status, workers and immutable extraction records. Embedded PDF text is available in every build; scanned pages use the optional bundled OCR/rendering engine. Workers bind execution to the recorded evidence version and checksum. AI suggestions use the existing configured provider and carry source quotes/pages; financial commands remain separate human decisions.

PDF/image decoding runs in a disposable child of the trusted runtime executable, before configuration or database initialization. Input/output limits, two concurrent process slots and a wall-clock deadline bound each attempt. If a caller is dropped, its supervisor retains the slot until completion or the deadline and kills/reaps the child before releasing it. The child receives only explicit OCR/runtime loader settings. This isolates parser failure from the server but does not impose an operating-system memory limit.

The shared platform-neutral client owns job requests, result interpretation, exact line-total checks and an explicit signed-amount CSV mapping. TanStack queries poll active jobs and stop at terminal states. Web/native review screens choose bill, statement or general-document behavior from authoritative document type. Original files remain accessible. A reviewed statement goes through the existing stage/parse/commit banking import; large derived CSVs retain links to the source evidence and extraction run.

Bill confirmation saves the reviewed form and its resolved currency before the first mutation. A missing currency waits for an explicit value or the workspace profile; it is never guessed. Late profile or extraction results cannot change an already-confirmed retry payload. Accepted bill and prepared import receipts are persisted before the next command so a lost response resumes the same operation.

Shared vector artwork follows ledger paper, source documents and banking activity, with one violet focal accent. Existing financial typography and semantic status colors remain. Auth retains OIDC PKCE and local session bootstrap, using a shared callback promise rather than a one-way effect flag. Internal return paths are validated and expired/cancelled flows provide explicit retry.

Verification separates unit/contract tests, database worker proof, packaged-runtime proof and rendered UI review. Fixture screenshots demonstrate layout only, never configured-provider or real-database success.
