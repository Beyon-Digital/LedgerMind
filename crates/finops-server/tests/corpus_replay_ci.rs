use std::convert::Infallible;
use std::path::PathBuf;

use finops_server::corpus::{CorpusEntry, GoldenCorpus, ReplayTarget, replay_corpus};
use serde_json::Value;

/// Phase-0 replay target. It proves that every captured entry is loadable,
/// fixture-addressable, and accepted by the production comparator. Later
/// perimeter/full P12 tasks replace `execute` with the live Rust server driver
/// without replacing this comparator or replay loop.
struct CapturedResponseTarget {
    seeded_fixtures: Vec<String>,
}

impl ReplayTarget for CapturedResponseTarget {
    type Error = Infallible;

    fn object_store_provider(&self) -> &str {
        "stub"
    }

    fn seed_fixture(&mut self, fixture: &str) -> Result<(), Self::Error> {
        self.seeded_fixtures.push(fixture.to_owned());
        Ok(())
    }

    fn execute(&mut self, entry: &CorpusEntry) -> Result<Value, Self::Error> {
        Ok(entry.response.clone())
    }
}

#[test]
fn captured_corpus_replays_through_workspace_comparator() {
    let corpus_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/api/corpus/golden-corpus.json");
    let corpus = GoldenCorpus::load(corpus_path).expect("captured corpus must be valid");
    let mut target = CapturedResponseTarget {
        seeded_fixtures: Vec::new(),
    };

    let report = replay_corpus(&corpus, &mut target);

    assert!(
        report.passed(),
        "corpus replay contract failed: {report:#?}"
    );
    assert_eq!(report.entries.len(), corpus.entries.len());
    assert_eq!(target.seeded_fixtures.len(), corpus.entries.len());
    assert_eq!(corpus.provider_pins.document_store_provider, "stub");
    assert!(corpus.entries.iter().all(|entry| {
        !entry.fixture.is_empty() && target.seeded_fixtures.contains(&entry.fixture)
    }));
}
