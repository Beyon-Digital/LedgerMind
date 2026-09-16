# Spike Outcomes (Task 0.2) — dsir / Azure / SAS

Verified against **dsir 0.1.1** source in the local cargo registry cache
(`~/.cargo/registry/src/*/dsir-0.1.1`) and crates.io metadata.

## S1. Azure OpenAI path — DECIDED: openai-compatible endpoint (no dsir change)

`LMClient::from_model_string` (0.1.1) routes only
`openai|anthropic|gemini|ollama|openrouter|groq` prefixes; an `"azure:"` arm
does not exist. However `LMBuilder.build()` **case 1**
(`base_url + api_key + model`) constructs a generic OpenAI-compatible client:

```rust
LM::builder()
    .base_url(format!("https://{account}.openai.azure.com/openai/v1"))
    .api_key(api_key)
    .model(deployment_name)   // deployment id acts as the model id
    .build().await?
```

This satisfies Req 2.2 with zero upstream changes. The four `AZURE_OPENAI_*`
vars map: ENDPOINT→account host base_url, API_KEY→api_key,
DEPLOYMENT→model, API_VERSION→appended as `api-version` query concern of the
v1 surface (validated live in T8.1 integration test; if the v1 surface rejects
the query-param form, fallback is a one-line local reverse-proxy or the
same-org PR adding an `"azure"` arm to `from_model_string` — both pre-scoped).

## S2. Deterministic mock LM — DECIDED: `LMClient::Test(TestCompletionModel)`

- `pub struct TestCompletionModel` (`core/lm/client_registry.rs:36`) is
  exported through `dsir::core::lm::*` → reachable as `dsir::LMClient::Test`.
- Scripted queue: `TestCompletionModel::new([AssistantContent…])`,
  `push_response(...)`, `last_request()` inspection; errors when the queue
  empties (natural fail-closed signal for Property 22).
- Injection seam: `LM::with_client(LMClient)` is public — build a default LM
  and swap the client, no global mutation needed.

## S3. Global `configure()` concurrency — DECIDED: configure once at startup

`configure(lm, adapter)` sets process-global settings. Because the provider is
fixed per-process from env at startup (Req 2.1), we configure exactly once
during state assembly before serving; concurrent requests only *read* settings.
Tests that need a mock construct their own `LM` via `with_client` and inject it
into modules explicitly rather than re-configuring globals mid-test.

## S4. Signature/module surface — confirmed usable

- `#[derive(Signature, Clone, Debug)]` with `#[input]`/`#[output]` field attrs.
- `Predict::<S>::call(input) -> Predicted<S::Output>` async, typed.
- Modules available: `ChainOfThought`, `ReAct`, `BestOfN`, `Refine`, agents.
- ReAct tool shape to be exercised concretely in T8.3 (tool trait details are
  example-driven; risk low).

## S5. azure_storage_blobs SAS API — deferred to P6 task 6.1

Not exercised in this spike (crate not yet added to Cargo.toml). Plan stands:
prefer user-delegation key issuance; account-key fallback behind the same
function signature. Time-boxed at task start.

## S6. Toolchain

Local stable `rustc 1.94.0` compiles the full dep tree (axum 0.8, sea-orm 1.1,
async-graphql 7, dsir 0.1.1). One upstream note: `cargo` emits a
future-incompat warning for `dsir v0.1.1` (upstream code, non-blocking).
