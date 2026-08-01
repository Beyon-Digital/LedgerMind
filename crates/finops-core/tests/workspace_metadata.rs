use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::process::Command;

use serde_json::Value;

const EXPECTED_MEMBERS: [&str; 5] = [
    "finops-copilot",
    "finops-core",
    "finops-db",
    "finops-ledger",
    "finops-server",
];

#[test]
fn workspace_members_targets_and_dependency_boundaries_match_the_design() {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("finops-core must be located under <workspace>/crates");
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1"])
        .current_dir(workspace_root)
        .output()
        .expect("cargo metadata must run");

    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let metadata: Value = serde_json::from_slice(&output.stdout).expect("metadata must be JSON");
    let packages = metadata["packages"]
        .as_array()
        .expect("metadata packages must be an array");
    let workspace_member_ids: HashSet<&str> = metadata["workspace_members"]
        .as_array()
        .expect("workspace_members must be an array")
        .iter()
        .map(|id| id.as_str().expect("workspace member id must be a string"))
        .collect();
    let packages_by_id: HashMap<&str, &Value> = packages
        .iter()
        .map(|package| {
            (
                package["id"].as_str().expect("package id must be a string"),
                package,
            )
        })
        .collect();

    let actual_members: BTreeSet<&str> = workspace_member_ids
        .iter()
        .map(|id| {
            packages_by_id[id]["name"]
                .as_str()
                .expect("package name must be a string")
        })
        .collect();
    let expected_members: BTreeSet<&str> = EXPECTED_MEMBERS.into_iter().collect();
    assert_eq!(actual_members, expected_members);

    let binary_targets: Vec<(&str, &str)> = workspace_member_ids
        .iter()
        .flat_map(|id| {
            let package = packages_by_id[id];
            let package_name = package["name"].as_str().expect("package name");
            package["targets"]
                .as_array()
                .expect("targets must be an array")
                .iter()
                .filter(|target| {
                    target["kind"]
                        .as_array()
                        .expect("target kind must be an array")
                        .iter()
                        .any(|kind| kind.as_str() == Some("bin"))
                })
                .map(move |target| {
                    (
                        package_name,
                        target["name"]
                            .as_str()
                            .expect("target name must be a string"),
                    )
                })
        })
        .collect();
    assert_eq!(binary_targets, vec![("finops-server", "finops-server")]);

    let resolve_nodes: HashMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .expect("resolved dependency nodes must be present")
        .iter()
        .map(|node| (node["id"].as_str().expect("node id must be a string"), node))
        .collect();

    for isolated_crate in ["finops-core", "finops-db", "finops-ledger"] {
        let root_id = workspace_member_ids
            .iter()
            .copied()
            .find(|id| packages_by_id[id]["name"].as_str() == Some(isolated_crate))
            .expect("isolated workspace crate must exist");
        assert_dependency_absent(root_id, "dsir", &packages_by_id, &resolve_nodes);
    }

    let direct_dsir_dependents: BTreeSet<&str> = workspace_member_ids
        .iter()
        .filter_map(|id| {
            let package = packages_by_id[id];
            package["dependencies"]
                .as_array()
                .expect("dependencies must be an array")
                .iter()
                .any(|dependency| dependency["name"].as_str() == Some("dsir"))
                .then(|| package["name"].as_str().expect("package name"))
        })
        .collect();
    assert_eq!(direct_dsir_dependents, BTreeSet::from(["finops-copilot"]));
}

fn assert_dependency_absent<'a>(
    root_id: &'a str,
    forbidden_name: &str,
    packages_by_id: &HashMap<&'a str, &'a Value>,
    resolve_nodes: &HashMap<&'a str, &'a Value>,
) {
    let mut pending = vec![root_id];
    let mut visited = HashSet::new();

    while let Some(package_id) = pending.pop() {
        if !visited.insert(package_id) {
            continue;
        }

        let package_name = packages_by_id[package_id]["name"]
            .as_str()
            .expect("package name must be a string");
        assert_ne!(
            package_name, forbidden_name,
            "{forbidden_name} must be absent from the dependency closure"
        );

        let node = resolve_nodes
            .get(package_id)
            .expect("every resolved package must have a dependency node");
        pending.extend(
            node["deps"]
                .as_array()
                .expect("node deps must be an array")
                .iter()
                .map(|dependency| {
                    dependency["pkg"]
                        .as_str()
                        .expect("dependency package id must be a string")
                }),
        );
    }
}
