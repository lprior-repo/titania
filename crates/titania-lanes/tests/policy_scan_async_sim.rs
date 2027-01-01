use std::path::Path;

use tempfile::TempDir;
use titania_lanes::{
    LaneReport,
    policy_scan::{
        async_sim::{
            AsyncSimVerdict, RULE_TOKIO_WITHOUT_TURMOIL, RULE_TURMOIL_SIM_MISSING,
            scan_async_simulation,
        },
        scan_policy_inputs,
    },
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const NET_LIB: &str = "use tokio::net::TcpListener;\n\npub async fn bind() -> std::io::Result<TcpListener> {\n    TcpListener::bind(\"127.0.0.1:0\").await\n}\n";

const SIM_TEST: &str = r#"
use std::time::Duration;

#[test]
fn echo_round_trips() -> turmoil::Result {
    let mut sim = turmoil::Builder::new().simulation_duration(Duration::from_secs(5)).build();
    sim.host("server", || async { Ok(()) });
    sim.client("client", async { Ok(()) });
    sim.run()
}
"#;

const COMMENTED_SIM: &str = r#"
// turmoil::Builder::new().build().run()
#[test]
fn not_a_sim() {
    let text = "turmoil::Builder::new() .run()";
    assert!(!text.is_empty());
}
"#;

fn write(dir: &TempDir, relative: &str, content: &str) -> std::io::Result<()> {
    let path = dir.path().join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, content)
}

fn package(deps: &str) -> String {
    format!("[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n{deps}")
}

fn scan(
    dir: &TempDir,
    manifest: &str,
) -> Result<(AsyncSimVerdict, LaneReport), Box<dyn std::error::Error>> {
    let mut report = LaneReport::new();
    let verdict = scan_async_simulation(dir.path(), Path::new(manifest), &mut report)?;
    Ok((verdict, report))
}

#[test]
fn crate_without_tokio_is_not_applicable() -> TestResult {
    let dir = TempDir::new()?;
    write(&dir, "Cargo.toml", &package("[dependencies]\nserde = \"1\"\n"))?;
    let (verdict, report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::NoTokio);
    assert!(report.is_clean());
    Ok(())
}

#[test]
fn dev_only_tokio_is_not_applicable() -> TestResult {
    let dir = TempDir::new()?;
    write(&dir, "Cargo.toml", &package("[dev-dependencies]\ntokio = \"1\"\n"))?;
    let (verdict, _report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::NoTokio);
    Ok(())
}

#[test]
fn workspace_root_without_package_is_not_applicable() -> TestResult {
    let dir = TempDir::new()?;
    write(&dir, "Cargo.toml", "[workspace]\n\n[dependencies]\ntokio = \"1\"\n")?;
    let (verdict, _report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::NoTokio);
    Ok(())
}

#[test]
fn tokio_without_turmoil_is_rejected_at_the_tokio_line() -> TestResult {
    let dir = TempDir::new()?;
    write(
        &dir,
        "Cargo.toml",
        &package(
            "[dependencies]\nserde = \"1\"\ntokio = { version = \"1\", features = [\"full\"] }\n",
        ),
    )?;
    write(&dir, "src/lib.rs", NET_LIB)?;
    let (verdict, report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingTurmoil);
    assert_eq!(report.finding_count(), 1, "{}", report.render());
    let finding = &report.findings()[0];
    assert_eq!(finding.rule().as_str(), RULE_TOKIO_WITHOUT_TURMOIL);
    assert_eq!(finding.path(), "Cargo.toml");
    assert_eq!(finding.line(), 8);
    Ok(())
}

#[test]
fn workspace_inherited_tokio_counts() -> TestResult {
    let dir = TempDir::new()?;
    write(&dir, "Cargo.toml", &package("[dependencies]\ntokio.workspace = true\n"))?;
    write(&dir, "src/lib.rs", NET_LIB)?;
    let (verdict, _report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingTurmoil);
    Ok(())
}

#[test]
fn renamed_tokio_counts() -> TestResult {
    let dir = TempDir::new()?;
    write(
        &dir,
        "Cargo.toml",
        &package("[dependencies]\nrt = { package = \"tokio\", version = \"1\" }\n"),
    )?;
    write(&dir, "src/lib.rs", NET_LIB)?;
    let (verdict, _report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingTurmoil);
    Ok(())
}

#[test]
fn target_specific_tokio_counts() -> TestResult {
    let dir = TempDir::new()?;
    write(&dir, "Cargo.toml", &package("[target.'cfg(unix)'.dependencies]\ntokio = \"1\"\n"))?;
    write(&dir, "src/lib.rs", NET_LIB)?;
    let (verdict, _report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingTurmoil);
    Ok(())
}

#[test]
fn turmoil_without_a_simulation_is_rejected() -> TestResult {
    let dir = TempDir::new()?;
    write(
        &dir,
        "Cargo.toml",
        &package("[dependencies]\ntokio = \"1\"\n\n[dev-dependencies]\nturmoil = \"0.7\"\n"),
    )?;
    write(&dir, "src/lib.rs", NET_LIB)?;
    write(&dir, "tests/commented.rs", COMMENTED_SIM)?;
    let (verdict, report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingSimulation);
    assert_eq!(report.findings()[0].rule().as_str(), RULE_TURMOIL_SIM_MISSING);
    Ok(())
}

#[test]
fn turmoil_simulation_test_passes() -> TestResult {
    let dir = TempDir::new()?;
    write(
        &dir,
        "Cargo.toml",
        &package("[dependencies]\ntokio = \"1\"\n\n[dev-dependencies]\nturmoil = \"0.7\"\n"),
    )?;
    write(&dir, "src/lib.rs", NET_LIB)?;
    write(&dir, "tests/sim.rs", SIM_TEST)?;
    let (verdict, report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::Simulated);
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn member_crates_are_checked_through_the_policy_scan() -> TestResult {
    let dir = TempDir::new()?;
    write(&dir, "crates/net/Cargo.toml", &package("[dependencies]\ntokio = \"1\"\n"))?;
    write(&dir, "crates/net/src/lib.rs", NET_LIB)?;
    let mut report = LaneReport::new();
    scan_policy_inputs(dir.path(), [Path::new("crates/net/Cargo.toml")], &mut report)?;
    let rules: Vec<&str> =
        report.findings().iter().map(|finding| finding.rule().as_str()).collect();
    assert!(rules.contains(&RULE_TOKIO_WITHOUT_TURMOIL), "{}", report.render());
    Ok(())
}

#[test]
fn shipped_turmoil_example_satisfies_the_gate() -> TestResult {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut report = LaneReport::new();
    let verdict =
        scan_async_simulation(&examples, Path::new("turmoil-echo/Cargo.toml"), &mut report)?;
    assert_eq!(verdict, AsyncSimVerdict::Simulated);
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

const SIM_MANIFEST_DEPS: &str =
    "[dependencies]\ntokio = \"1\"\n\n[dev-dependencies]\nturmoil = \"0.7\"\n";

fn sim_crate(dir: &TempDir, test_source: &str) -> TestResult {
    write(dir, "Cargo.toml", &package(SIM_MANIFEST_DEPS))?;
    write(dir, "src/lib.rs", NET_LIB)?;
    write(dir, "tests/sim.rs", test_source)?;
    Ok(())
}

#[test]
fn tokio_runtime_builder_is_not_a_turmoil_simulation() -> TestResult {
    let dir = TempDir::new()?;
    sim_crate(
        &dir,
        r"
use turmoil as _;

#[test]
fn not_a_sim() {
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    server.run();
}
",
    )?;
    let (verdict, _report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingSimulation);
    Ok(())
}

#[test]
fn simulation_outside_a_test_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    sim_crate(&dir, &SIM_TEST.replace("#[test]", ""))?;
    let (verdict, _report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingSimulation);
    Ok(())
}

#[test]
fn ignored_simulation_test_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    sim_crate(&dir, &SIM_TEST.replace("#[test]", "#[test]\n#[ignore = \"slow\"]"))?;
    let (verdict, _report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingSimulation);
    Ok(())
}

#[test]
fn imported_turmoil_builder_counts() -> TestResult {
    let dir = TempDir::new()?;
    sim_crate(
        &dir,
        r"
use turmoil::{Builder, Result};

mod sims {
    #[test]
    fn round_trip() -> super::Result {
        let mut sim = super::Builder::new().build();
        sim.run()
    }
}

#[test]
fn top_level() -> Result {
    let mut sim = Builder::new().build();
    sim.run()
}
",
    )?;
    let (verdict, report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::Simulated);
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn bare_builder_without_a_turmoil_import_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    sim_crate(
        &dir,
        r"
use turmoil as _;
use hyper::Builder;

#[test]
fn not_a_sim() {
    let mut server = Builder::new().build();
    server.run();
}
",
    )?;
    let (verdict, _report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingSimulation);
    Ok(())
}

#[test]
fn unparseable_manifest_naming_tokio_fails_closed() -> TestResult {
    let dir = TempDir::new()?;
    write(&dir, "Cargo.toml", "[package\nname = \"demo\"\n[dependencies]\ntokio = \"1\"\n")?;
    let (verdict, report) = scan(&dir, "Cargo.toml")?;
    assert!(matches!(verdict, AsyncSimVerdict::Unscanned(_)), "{verdict:?}");
    assert_eq!(report.findings()[0].rule().as_str(), RULE_TURMOIL_SIM_MISSING);
    assert_eq!(report.findings()[0].line(), 4);
    Ok(())
}

#[test]
fn dotted_dependency_table_finding_points_at_its_header() -> TestResult {
    let dir = TempDir::new()?;
    write(&dir, "Cargo.toml", &package("[dependencies.tokio]\nversion = \"1\"\n"))?;
    write(&dir, "src/lib.rs", NET_LIB)?;
    let (verdict, report) = scan(&dir, "Cargo.toml")?;
    assert_eq!(verdict, AsyncSimVerdict::MissingTurmoil);
    assert_eq!(report.findings()[0].line(), 6);
    Ok(())
}
