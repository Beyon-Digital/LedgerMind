# verification/ — evidence records

One directory per accepted task or gate: `verification/<TASK_ID>/`.

Each record contains (handoff §22.4): task ID, base + integrated SHAs,
contract version/hash, changed files, commands + exit codes, named test
assertions, executed/skipped/failed counts, DB engine/version,
migration/replay comparison where relevant, benchmark artifacts where needed,
limitations, reviewer decisions.

A green run with a skipped required suite is **BLOCKED**, not PASS.
Gate directories (`P12`, `G02`, `O06`, `E08`, `R03`) additionally hold the
independent-review evidence required for gate approval.
