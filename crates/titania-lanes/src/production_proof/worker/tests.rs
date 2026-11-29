use std::{fs, path::Path, process::Command, time::Duration};

use anyhow::{Context as _, Result};
use tempfile::tempdir;

use super::{Execution, LIMIT, capped_command, run};

#[test]
fn output_cap_denies_even_when_the_child_exits_zero() -> Result<()> {
    let evidence = tempdir()?;
    let mut command = Command::new("/usr/bin/prlimit");
    let _configured = capped_command(&mut command).args([
        "/bin/sh",
        "-c",
        "head -c 1048576 /dev/zero; printf 'stderr retained' >&2",
    ]);
    let (outcome, _) = run(&mut command, evidence.path(), Duration::from_secs(2))?;
    assert_eq!(outcome.code, Some(0));
    assert_eq!(outcome.execution(), Execution::Failure);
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
    assert_eq!(outcome.execution(), Execution::TimedOut);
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
