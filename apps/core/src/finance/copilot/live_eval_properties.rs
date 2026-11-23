//! Properties of the live eval adapter's gate (Phase 2e-6, requirement 5.2),
//! kept out of the `enterprise` module because the container suites include
//! that module's source and have no proptest.
//!
//! The property drives `LiveModelAdapter::evaluate` itself over a stub
//! [`EvalLmSource`] that records whether it was asked to describe the
//! provider or to build a model, and never builds one.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use proptest::prelude::*;
use uuid::Uuid;

use super::enterprise::{
    AdapterError, EvalCaseKind, EvalCaseRow, EvalLmSource, EvalTarget, LiveModelAdapter,
    ModelAdapter, ProviderCatalog, REFUSE_BUILD_FAILED, REFUSE_MODEL_NOT_IN_CATALOG,
    REFUSE_PROVIDER_MISMATCH, REFUSE_PROVIDER_UNCONFIGURED, REFUSE_TENANT_NOT_ENABLED,
};

const KINDS: [&str; 4] = ["mock", "azure_openai", "hosted", "openai"];
const MODELS: [&str; 4] = ["openai:gpt-4o-mini", "gpt-4o", "dep-a", ""];

/// A source with a fixed answer that counts what it was asked.
struct Stub {
    catalog: Option<ProviderCatalog>,
    describes: AtomicUsize,
    builds: AtomicUsize,
}

impl EvalLmSource for Stub {
    fn describe(&self) -> Option<ProviderCatalog> {
        self.describes.fetch_add(1, Ordering::SeqCst);
        self.catalog.clone()
    }

    fn build<'a>(
        &'a self,
        _catalog: &'a ProviderCatalog,
        _model: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<dsir::LM>> + Send + 'a>> {
        self.builds.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { None })
    }
}

fn tenant(i: u8) -> Uuid {
    Uuid::from_u128(0x6e00 + u128::from(i))
}

fn case() -> EvalCaseRow {
    EvalCaseRow {
        case_id: Uuid::nil(),
        dataset_id: Uuid::nil(),
        entity_id: Uuid::nil(),
        case_key: "0".into(),
        kind: EvalCaseKind::Qa,
        spec: serde_json::json!({"question": "What is due this week?"}),
        row_version: 1,
    }
}

/// The first refusal the gate's order gives, or `None` when every check
/// passes and the model is built.
fn expected(
    allowlist: &HashSet<Uuid>,
    target: &EvalTarget,
    catalog: Option<&ProviderCatalog>,
) -> Option<&'static str> {
    if !target.tenant_id.is_some_and(|t| allowlist.contains(&t)) {
        return Some(REFUSE_TENANT_NOT_ENABLED);
    }
    let catalog = match catalog {
        None => return Some(REFUSE_PROVIDER_UNCONFIGURED),
        Some(c) => c,
    };
    if target.provider != catalog.kind {
        return Some(REFUSE_PROVIDER_MISMATCH);
    }
    if !catalog.models.contains(&target.model) {
        return Some(REFUSE_MODEL_NOT_IN_CATALOG);
    }
    None
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Property 16: live gate refusal. Over arbitrary (allowlist, tenant,
    /// provider kind, catalog, target provider, target model), a model is
    /// built only when the workspace is on the allowlist, the run's provider
    /// equals the provider's kind and the run's model is in its catalog;
    /// every other combination is refused with the first applicable reason
    /// in the order tenant, provider configured, provider kind, catalog, and
    /// the provider is described only for an allowlisted workspace.
    /// Validates: Requirements 5.2.
    #[test]
    fn live_gate_builds_only_for_an_enabled_matching_catalog_model(
        allowlist in proptest::collection::hash_set(0u8..4, 0..4),
        run_tenant in proptest::option::of(0u8..5),
        configured in proptest::option::of((
            0usize..KINDS.len(),
            proptest::collection::hash_set(0usize..MODELS.len(), 0..MODELS.len()),
        )),
        target_kind in 0usize..KINDS.len(),
        target_model in 0usize..MODELS.len(),
    ) {
        let allowlist: HashSet<Uuid> = allowlist.into_iter().map(tenant).collect();
        let catalog = configured.map(|(kind, models)| ProviderCatalog {
            kind: KINDS[kind].to_string(),
            models: models.into_iter().map(|m| MODELS[m].to_string()).collect(),
            settings: None,
        });
        let target = EvalTarget {
            tenant_id: run_tenant.map(tenant),
            provider: KINDS[target_kind].to_string(),
            model: MODELS[target_model].to_string(),
            profile_id: None,
        };
        let stub = Arc::new(Stub {
            catalog: catalog.clone(),
            describes: AtomicUsize::new(0),
            builds: AtomicUsize::new(0),
        });
        let adapter = LiveModelAdapter::new(stub.clone(), allowlist.clone());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let c = case();
        let outcome = runtime.block_on(adapter.evaluate(
            &c,
            &target,
            1_000,
            Duration::from_secs(5),
        ));

        let want = expected(&allowlist, &target, catalog.as_ref());
        let built = stub.builds.load(Ordering::SeqCst);
        prop_assert_eq!(built, usize::from(want.is_none()));
        prop_assert_eq!(
            outcome.expect_err("the stub never builds a model"),
            AdapterError::refused(want.unwrap_or(REFUSE_BUILD_FAILED))
        );
        let enabled = target.tenant_id.is_some_and(|t| allowlist.contains(&t));
        prop_assert_eq!(stub.describes.load(Ordering::SeqCst), usize::from(enabled));
    }
}
