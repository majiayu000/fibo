//! Keep the shared data usable in the standalone relay, and the native model
//! independent of the phone protocol. Cargo resolves renames and target sections.
use serde::Deserialize;
use std::process::Command;

#[derive(Deserialize)]
struct Workspace {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    kind: Option<String>,
}

#[test]
fn native_and_remote_depend_on_portable_types() {
    let output = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["metadata", "--no-deps", "--offline", "--format-version=1"])
        .output()
        .unwrap();
    let workspace: Workspace = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&output.stderr)));
    let dependencies = |name: &str| {
        let package = workspace.packages.iter().find(|p| p.name == name).unwrap();
        let mut names: Vec<_> = package
            .dependencies
            .iter()
            .filter(|d| d.kind.as_deref() != Some("dev"))
            .filter(|d| name == "fibo-core-types" || d.name.starts_with("fibo-"))
            .map(|d| d.name.as_str())
            .collect();
        names.sort_unstable();
        names
    };
    assert_eq!(
        dependencies("fibo-core"),
        ["fibo-core-types", "fibo-platform"]
    );
    assert_eq!(dependencies("fibo-remote"), ["fibo-core-types"]);
    assert_eq!(dependencies("fibo-core-types"), ["serde", "serde_json"]);
}
