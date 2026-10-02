# A01 registration — controller-applied edits

The `grounding` module compiles and passes its full container suite via the
`#[path]`-include shim in `tests-container/tests/finance_agent_grounding.rs`
(`pub mod copilot` is not wired yet). Two edits wire it into `core_lib`:

## 1. `apps/core/src/finance/mod.rs` — add one line

Keep alphabetical order — insert between `context` and `evidence`:

```rust
pub mod authorization;
pub mod commands;
pub mod commercial;
pub mod context;
pub mod copilot;      // <-- new line
pub mod evidence;
pub mod identity;
pub mod jobs;
pub mod migration;
pub mod posting;
pub mod workflow;
```

## 2. New file `apps/core/src/finance/copilot/mod.rs`

```rust
//! Finance OS copilot integration — the grounding/bridge surface (A01).
//!
//! `grounding` bridges the *existing* copilot tool registry
//! (`crate::copilot::tools`) onto the kernel: bounded evidence resolution,
//! service-principal-scoped memory provenance, and the shared
//! command-envelope + bound-approval path for mutating tool calls. The
//! existing copilot runtime in `apps/core/src/copilot/` stays untouched;
//! this module only reads its tool contract.

pub mod grounding;
```

## What the controller does NOT need to do

- **No tool-registry edits.** The bridge reads `copilot::tools` metadata
  (`required_scope`, `effect`) but registers nothing new — `authorize` is
  consulted by callers before dispatch. No `apps/core/src/copilot/*` file
  changes anywhere (the tree is read-only for this lane).
- **No router/lib.rs edits** beyond the one `pub mod copilot;` line above —
  grounding exports are namespaced under `finance::copilot::grounding::*`.
- **No api-client or REST surface changes** — grounding is a library
  surface consumed by later copilot lanes, not a new endpoint.

## Callers later lanes will wire (informational, not requested edits)

- The existing copilot runtime's tool-dispatch site calls
  `grounding::authorize(ctx, tool)`; `RequiresApproval` decisions route
  through `propose`/`execute` instead of the legacy direct dispatch.
- `grounding::ground` answers "what do we know about X" context assembly;
  `grounding::record_note`/`notes_for_scope` are the memory write/read path.
