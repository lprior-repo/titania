use std::{fs, path::Path, process::Command, time::Duration};

use anyhow::{Context as _, Result};
use tempfile::tempdir;

use crate::production_proof::{ProofError, VerdictError, decode_verifier_verdict};

use super::{
    Execution, LIMIT, RUST_ID, adjudicate, canonical_absolute, capped_command, probe, run, stdout,
    validate_rust_id,
};

#[test]
fn output_cap_denies_even_when_the_child_exits_zero() -> Result<()> {
    let evidence = tempdir()?;
    let mut command = Command::new("/usr/bin/prlimit");
    let _configured = capped_command(&mut command).args([
        "/bin/sh",
        "-c",
        "head -c 1048576 /dev/zero; printf 'stderr retained' >&2",
    ]);
    let (outcome, stdout) = run(&mut command, evidence.path(), Duration::from_secs(2))?;
    assert_eq!(outcome.code, Some(0));
    assert!(matches!(adjudicate(&outcome, stdout), Err(ProofError::OutputLimit)));
    assert_eq!(fs::metadata(evidence.path().join("verus.stdout"))?.len(), LIMIT);
    assert_eq!(fs::read(evidence.path().join("verus.stderr"))?, b"stderr retained");
    Ok(())
}

#[test]
fn timeout_reaps_group_and_preserves_both_partial_streams() -> Result<()> {
    let evidence = tempdir()?;
    let mut command = Command::new("/bin/sh");
    let _configured = command.args([
        "-c",
        "trap '' TERM; sleep 10 & pid=$!; printf '%s\\n' \"$pid\"; printf 'started' >&2; wait \"$pid\"",
    ]);
    let (outcome, _) = run(&mut command, evidence.path(), Duration::from_millis(750))?;
    let descendant =
        fs::read_to_string(evidence.path().join("verus.stdout"))?.trim().parse::<u32>()?;
    assert_eq!(outcome.execution()?, Execution::TimedOut);
    assert_eq!(outcome.signal, Some(9));
    assert_eq!(fs::read(evidence.path().join("verus.stderr"))?, b"started");
    let status = Path::new("/proc").join(descendant.to_string()).join("status");
    assert!(
        (0..40).any(|_| {
            std::thread::sleep(Duration::from_millis(5));
            match fs::read_to_string(&status) {
                Ok(text) => text.lines().any(|line| line.starts_with("State:\tZ")),
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            }
        }),
        "descendant {descendant} is still alive: {:?}",
        fs::read_to_string(status).context("reading process state after KILL")
    );
    Ok(())
}

#[test]
fn positive_frame_cannot_override_failed_or_timed_out_execution() -> Result<()> {
    let positive = include_bytes!("../../../../../fuzz/corpus/fuzz_verifier_verdict/valid");
    assert_eq!(decode_verifier_verdict(positive)?, 3);

    let fixture = tempdir()?;
    let frame = fixture.path().join("frame");
    fs::write(&frame, positive)?;
    let failed = tempdir()?;
    let mut command = Command::new("/bin/sh");
    let _configured = command.args(["-c", "cat \"$1\"; exit 17", "verifier"]).arg(&frame);
    let (observation, stdout) = run(&mut command, failed.path(), Duration::from_secs(2))?;
    assert_eq!(observation.code, Some(17));
    assert_eq!(fs::read(failed.path().join("verus.stdout"))?, positive);
    assert!(matches!(
        adjudicate(&observation, stdout),
        Err(ProofError::Verdict(VerdictError::Failed))
    ));

    let timed_out = tempdir()?;
    let mut command = Command::new("/bin/sh");
    let _configured = command
        .args(["-c", "cat \"$1\"; head -c 1048576 /dev/zero >&2; exec sleep 10", "verifier"])
        .arg(&frame);
    let (observation, stdout) = run(&mut command, timed_out.path(), Duration::from_secs(1))?;
    assert_eq!(fs::read(timed_out.path().join("verus.stdout"))?, positive);
    assert_eq!(fs::metadata(timed_out.path().join("verus.stderr"))?.len(), LIMIT);
    assert!(matches!(
        adjudicate(&observation, stdout),
        Err(ProofError::Verdict(VerdictError::TimedOut))
    ));
    Ok(())
}

#[test]
fn canonical_absolute_requires_an_absolute_path() -> Result<()> {
    assert!(matches!(canonical_absolute("relative/rustc"), Err(ProofError::RustInfrastructure)));
    assert_eq!(canonical_absolute("/")?, Path::new("/"));
    Ok(())
}

#[test]
fn rust_identity_needs_each_line_exactly_once() {
    let exact = RUST_ID.join("\n");
    assert!(validate_rust_id(&exact).is_ok());
    let missing = RUST_ID.iter().skip(1).copied().collect::<Vec<_>>().join("\n");
    assert!(matches!(validate_rust_id(&missing), Err(ProofError::RustInfrastructure)));
    let doubled = format!("{exact}\n{}", RUST_ID.first().copied().unwrap_or_default());
    assert!(matches!(validate_rust_id(&doubled), Err(ProofError::RustInfrastructure)));
}

#[test]
fn stdout_reports_failure_and_returns_success_output() -> Result<()> {
    let failed = stdout(Command::new("/bin/sh").args(["-c", "printf oops >&2; exit 3"]));
    assert!(matches!(failed, Err(ProofError::RustProbe(message)) if message == "oops"));
    assert_eq!(stdout(Command::new("/bin/sh").args(["-c", "printf ready"]))?, "ready");
    Ok(())
}

#[test]
fn a_hanging_toolchain_probe_is_stopped() {
    let hung = probe(Command::new("/bin/sh").args(["-c", "sleep 10"]), Duration::from_millis(200));
    assert!(matches!(hung, Err(ProofError::RustProbe(message)) if message == "timed out"));
}
