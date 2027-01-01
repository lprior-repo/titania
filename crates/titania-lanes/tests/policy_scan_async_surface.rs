use std::path::Path;

use tempfile::TempDir;
use titania_lanes::{
    LaneReport,
    policy_scan::async_sim::{
        AsyncSimVerdict, RULE_TOKIO_CLOCK_NOT_PAUSED, RULE_TOKIO_WITHOUT_TURMOIL,
        scan_async_simulation,
    },
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const TOKIO_ONLY: &str = "[dependencies]\ntokio = \"1\"\n";

const CLOCK_LIB: &str = r"
use std::time::Duration;

pub async fn settle() {
    tokio::time::sleep(Duration::from_millis(5)).await;
}
";

const TASK_LIB: &str = r"
pub async fn sum(values: Vec<u32>) -> u32 {
    let (sender, mut receiver) = tokio::sync::mpsc::channel(4);
    tokio::spawn(async move {
        for value in values {
            if sender.send(value).await.is_err() {
                break;
            }
        }
    });
    let mut total = 0;
    while let Some(value) = receiver.recv().await {
        total += value;
    }
    total
}
";

const PAUSED_ATTRIBUTE_TEST: &str = r"
#[tokio::test(start_paused = true)]
async fn settles_on_a_paused_clock() {
    demo::settle().await;
}
";

const PAUSE_CALL_TEST: &str = r"
#[tokio::test]
async fn settles_after_pausing() {
    tokio::time::pause();
    demo::settle().await;
}
";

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

fn scan(dir: &TempDir) -> Result<(AsyncSimVerdict, LaneReport), Box<dyn std::error::Error>> {
    let mut report = LaneReport::new();
    let verdict = scan_async_simulation(dir.path(), Path::new("Cargo.toml"), &mut report)?;
    Ok((verdict, report))
}

fn crate_with(dir: &TempDir, deps: &str, files: &[(&str, &str)]) -> TestResult {
    write(dir, "Cargo.toml", &package(deps))?;
    for (relative, content) in files {
        write(dir, relative, content)?;
    }
    Ok(())
}

#[test]
fn clock_only_tokio_without_a_paused_clock_test_is_rejected() -> TestResult {
    let dir = TempDir::new()?;
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", CLOCK_LIB)])?;
    let (verdict, report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::MissingPausedClock);
    assert_eq!(report.finding_count(), 1, "{}", report.render());
    assert_eq!(report.findings()[0].rule().as_str(), RULE_TOKIO_CLOCK_NOT_PAUSED);
    assert_eq!(report.findings()[0].line(), 7);
    Ok(())
}

#[test]
fn start_paused_test_satisfies_a_clock_only_crate() -> TestResult {
    let dir = TempDir::new()?;
    crate_with(
        &dir,
        TOKIO_ONLY,
        &[("src/lib.rs", CLOCK_LIB), ("tests/clock.rs", PAUSED_ATTRIBUTE_TEST)],
    )?;
    let (verdict, report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::ClockPaused);
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn pause_call_in_a_test_satisfies_a_clock_only_crate() -> TestResult {
    let dir = TempDir::new()?;
    crate_with(
        &dir,
        TOKIO_ONLY,
        &[("src/lib.rs", CLOCK_LIB), ("tests/clock.rs", PAUSE_CALL_TEST)],
    )?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::ClockPaused);
    Ok(())
}

#[test]
fn ignored_paused_clock_test_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    let ignored = PAUSED_ATTRIBUTE_TEST.replace(
        "#[tokio::test(start_paused = true)]",
        "#[tokio::test(start_paused = true)]\n#[ignore]",
    );
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", CLOCK_LIB), ("tests/clock.rs", &ignored)])?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::MissingPausedClock);
    Ok(())
}

#[test]
fn paused_clock_outside_a_test_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    let helper = "pub fn freeze() {\n    tokio::time::pause();\n}\n";
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", CLOCK_LIB), ("tests/support.rs", helper)])?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::MissingPausedClock);
    Ok(())
}

#[test]
fn clock_imported_through_a_use_tree_counts() -> TestResult {
    let dir = TempDir::new()?;
    let source = "use tokio::{sync::Mutex, time::{sleep, Duration}};\n\npub async fn wait(lock: &Mutex<u8>) {\n    let _guard = lock.lock().await;\n    sleep(Duration::from_millis(1)).await;\n}\n";
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", source)])?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::MissingPausedClock);
    Ok(())
}

#[test]
fn clock_used_inside_a_select_macro_counts() -> TestResult {
    let dir = TempDir::new()?;
    let source = "pub async fn race(signal: tokio::sync::oneshot::Receiver<()>) {\n    tokio::select! {\n        _ = signal => {}\n        () = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}\n    }\n}\n";
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", source)])?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::MissingPausedClock);
    Ok(())
}

#[test]
fn tokio_used_only_for_tasks_needs_no_simulation() -> TestResult {
    let dir = TempDir::new()?;
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", TASK_LIB)])?;
    let (verdict, report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::NoTimingSurface);
    assert!(report.is_clean(), "{}", report.render());
    Ok(())
}

#[test]
fn network_use_inside_a_cfg_test_module_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    let source = format!(
        "{TASK_LIB}\n#[cfg(test)]\nmod tests {{\n    use tokio::net::TcpListener;\n\n    #[tokio::test]\n    async fn binds() {{\n        let _listener = TcpListener::bind(\"127.0.0.1:0\").await;\n        tokio::time::sleep(std::time::Duration::from_millis(1)).await;\n    }}\n}}\n"
    );
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", &source)])?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::NoTimingSurface);
    Ok(())
}

#[test]
fn network_use_in_cfg_test_module_files_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    let net = "use tokio::net::TcpStream;\n\npub async fn dial() {\n    let _stream = TcpStream::connect(\"127.0.0.1:1\").await;\n}\n";
    crate_with(
        &dir,
        TOKIO_ONLY,
        &[
            ("src/lib.rs", "pub mod transport;\n#[cfg(test)]\nmod transport_tests;\n"),
            ("src/transport.rs", &format!("{TASK_LIB}\n#[cfg(test)]\nmod tests;\n")),
            ("src/transport/tests.rs", net),
            ("src/transport_tests.rs", "mod reuse;\n"),
            ("src/transport_tests/reuse.rs", net),
        ],
    )?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::NoTimingSurface);
    Ok(())
}

#[test]
fn test_support_feature_module_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    let net = "pub async fn dial() {\n    let _stream = tokio::net::TcpStream::connect(\"127.0.0.1:1\").await;\n}\n";
    crate_with(
        &dir,
        TOKIO_ONLY,
        &[
            ("src/lib.rs", "#[cfg(any(test, feature = \"test-support\"))]\npub mod support;\n"),
            ("src/support.rs", net),
        ],
    )?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::NoTimingSurface);
    Ok(())
}

#[test]
fn not_test_cfg_network_module_still_counts() -> TestResult {
    let dir = TempDir::new()?;
    let net = "pub async fn dial() {\n    let _stream = tokio::net::TcpStream::connect(\"127.0.0.1:1\").await;\n}\n";
    crate_with(
        &dir,
        TOKIO_ONLY,
        &[("src/lib.rs", "#[cfg(not(test))]\npub mod live;\n"), ("src/live.rs", net)],
    )?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::MissingTurmoil);
    Ok(())
}

#[test]
fn network_use_only_under_tests_directory_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    let net = "#[tokio::test]\nasync fn dials() {\n    let _stream = tokio::net::TcpStream::connect(\"127.0.0.1:1\").await;\n}\n";
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", TASK_LIB), ("tests/net.rs", net)])?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::NoTimingSurface);
    Ok(())
}

#[test]
fn network_named_only_in_comments_and_strings_does_not_count() -> TestResult {
    let dir = TempDir::new()?;
    let source = format!(
        "// tokio::net::TcpStream is not used here\n{TASK_LIB}\npub const NOTE: &str = \"TcpListener\";\n"
    );
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", &source)])?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::NoTimingSurface);
    Ok(())
}

#[test]
fn hyper_client_counts_as_network() -> TestResult {
    let dir = TempDir::new()?;
    let source = "use hyper_util::client::legacy::Client;\n\npub fn build<C, B>(client: Client<C, B>) -> Client<C, B> {\n    client\n}\n";
    crate_with(&dir, TOKIO_ONLY, &[("src/lib.rs", source)])?;
    let (verdict, report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::MissingTurmoil);
    assert_eq!(report.findings()[0].rule().as_str(), RULE_TOKIO_WITHOUT_TURMOIL);
    Ok(())
}

#[test]
fn turmoil_simulation_also_satisfies_a_clock_only_crate() -> TestResult {
    let dir = TempDir::new()?;
    let sim = "#[test]\nfn settles() -> turmoil::Result {\n    let mut sim = turmoil::Builder::new().build();\n    sim.client(\"c\", async { demo::settle().await; Ok(()) });\n    sim.run()\n}\n";
    crate_with(
        &dir,
        "[dependencies]\ntokio = \"1\"\n\n[dev-dependencies]\nturmoil = \"0.7\"\n",
        &[("src/lib.rs", CLOCK_LIB), ("tests/sim.rs", sim)],
    )?;
    let (verdict, _report) = scan(&dir)?;
    assert_eq!(verdict, AsyncSimVerdict::ClockPaused);
    Ok(())
}

#[test]
fn finding_points_at_the_package_dependency_not_the_workspace_table() -> TestResult {
    let dir = TempDir::new()?;
    let manifest = "[workspace]\nmembers = []\n\n[workspace.dependencies]\ntokio = \"1\"\n\n[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\ntokio.workspace = true\n";
    write(&dir, "Cargo.toml", manifest)?;
    write(&dir, "src/lib.rs", CLOCK_LIB)?;
    let (_verdict, report) = scan(&dir)?;
    assert_eq!(report.findings()[0].line(), 12, "{}", report.render());
    Ok(())
}
