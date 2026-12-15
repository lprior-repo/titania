use std::path::PathBuf;

use titania_lanes::collect_rust_sources;

#[test]
fn titania_cache_sources_are_skipped() {
    let root = tempfile::tempdir().expect("create temp root");
    let src_dir = root.path().join("src");
    let cache_dir = root.path().join(".titania/cache/test/debug/build/generated/out");

    std::fs::create_dir_all(&src_dir).expect("create src dir");
    std::fs::create_dir_all(&cache_dir).expect("create cache dir");
    std::fs::write(src_dir.join("lib.rs"), "pub fn real() {}\n").expect("write source");
    std::fs::write(cache_dir.join("private.rs"), "use super::*;\n").expect("write cache source");

    let sources = collect_rust_sources(root.path()).expect("collect sources");

    assert_eq!(sources, vec![PathBuf::from("src/lib.rs")]);
}

fn write_source(root: &std::path::Path, relative: &str) {
    let file_path = root.join(relative);
    std::fs::create_dir_all(file_path.parent().expect("fixture file has parent"))
        .expect("create source parent");
    std::fs::write(file_path, "pub fn sample() {}\n").expect("write source");
}

fn write_manifest(root: &std::path::Path, relative: &str, body: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("manifest has parent")).expect("create dirs");
    std::fs::write(path, body).expect("write manifest");
}

#[test]
fn test_bench_example_build_and_fixture_sources_are_collected_for_filters_to_decide() {
    let root = tempfile::tempdir().expect("create temp root");
    let source_paths = [
        "src/lib.rs",
        "src/build.rs",
        "src/tests/x.rs",
        "build.rs",
        "tests/x.rs",
        "tests/fixtures/bad.rs",
        "benches/load.rs",
        "examples/demo.rs",
    ];
    source_paths.iter().for_each(|path| write_source(root.path(), path));

    let sources = collect_rust_sources(root.path()).expect("collect sources");

    let mut expected = source_paths.iter().map(PathBuf::from).collect::<Vec<_>>();
    expected.sort();
    assert_eq!(sources, expected);
}

#[test]
fn hidden_and_target_directories_are_skipped() {
    let root = tempfile::tempdir().expect("create temp root");
    ["src/lib.rs", ".git/x.rs", ".hidden/y.rs", "target/debug/z.rs", ".claude/worktrees/w/a.rs"]
        .iter()
        .for_each(|path| write_source(root.path(), path));

    let sources = collect_rust_sources(root.path()).expect("collect sources");

    assert_eq!(sources, vec![PathBuf::from("src/lib.rs")]);
}

#[test]
fn only_workspace_member_packages_are_walked() {
    let root = tempfile::tempdir().expect("create temp root");
    write_manifest(
        root.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\", \"fuzz\"]\nexclude = [\"crates/skipped\"]\n",
    );
    ["crates/a", "crates/skipped", "fuzz", "fixtures/strict/bad", "templates/t"]
        .iter()
        .for_each(|dir| write_manifest(root.path(), &format!("{dir}/Cargo.toml"), "[package]\n"));
    [
        "crates/a/src/lib.rs",
        "crates/a/tests/x.rs",
        "crates/skipped/src/lib.rs",
        "fuzz/tests/f.rs",
        "fixtures/strict/bad/src/lib.rs",
        "templates/t/src/lib.rs",
        "scripts/tool.rs",
    ]
    .iter()
    .for_each(|path| write_source(root.path(), path));

    let inventory = titania_lanes::collect_rust_inventory(root.path()).expect("inventory");

    assert_eq!(
        inventory.files,
        vec![
            PathBuf::from("crates/a/src/lib.rs"),
            PathBuf::from("crates/a/tests/x.rs"),
            PathBuf::from("fuzz/tests/f.rs"),
            PathBuf::from("scripts/tool.rs"),
        ]
    );
    assert_eq!(
        inventory.crate_roots,
        vec![PathBuf::from(""), PathBuf::from("crates/a"), PathBuf::from("fuzz")]
    );
}

#[test]
fn nested_non_member_project_is_skipped_when_root_is_a_single_crate() {
    let root = tempfile::tempdir().expect("create temp root");
    write_manifest(root.path(), "Cargo.toml", "[package]\nname = \"solo\"\n");
    write_manifest(root.path(), "vendor/dep/Cargo.toml", "[package]\n");
    ["src/lib.rs", "tests/x.rs", "vendor/dep/src/lib.rs"]
        .iter()
        .for_each(|path| write_source(root.path(), path));

    let inventory = titania_lanes::collect_rust_inventory(root.path()).expect("inventory");

    assert_eq!(inventory.files, vec![PathBuf::from("src/lib.rs"), PathBuf::from("tests/x.rs")]);
    assert_eq!(inventory.crate_roots, vec![PathBuf::from("")]);
}
