use std::process::{Child, Command, Stdio};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use wait_timeout::ChildExt;

use super::TERMINATION_GRACE;

#[cfg(unix)]
pub(super) fn configure_process_group(cmd: &mut Command) {
    let _ = cmd.process_group(0);
}

#[cfg(not(unix))]
pub(super) fn configure_process_group(_cmd: &mut Command) {}

pub(super) fn terminate_child_tree(child: &mut Child) {
    signal_process_group(child.id(), "TERM");
    let _exited = child.wait_timeout(TERMINATION_GRACE).is_ok();
    signal_process_group(child.id(), "KILL");
    let _reaped = child.kill().and_then(|()| child.wait_timeout(TERMINATION_GRACE)).is_ok();
}

#[cfg(unix)]
fn signal_process_group(child_id: u32, signal: &str) {
    let group = format!("-{child_id}");
    let _sent = Command::new("/bin/kill")
        .args(["-s", signal, "--", &group])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok();
}

#[cfg(not(unix))]
fn signal_process_group(_child_id: u32, _signal: &str) {}
