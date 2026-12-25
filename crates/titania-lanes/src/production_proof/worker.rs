use std::{
    env,
    ffi::OsString,
    fs::{File, OpenOptions},
    os::unix::process::{CommandExt, ExitStatusExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Output, Stdio},
    time::Duration,
};

use rustix::{
    io::Errno,
    process::{Pid, Signal, kill_process_group},
};
use serde::Serialize;
use wait_timeout::ChildExt as _;

use super::{
    ProofError, files,
    verdict::{self, Custody, Execution, VERUS_TOOLCHAIN},
};
#[cfg(test)]
mod tests;

const LIMIT: u64 = 1_048_576;
const WALL: Duration = Duration::from_secs(30);
const RUST_ID: &[&str] = &[
    "release: 1.95.0",
    "host: x86_64-unknown-linux-gnu",
    "commit-hash: 59807616e1fa2540724bfbac14d7976d7e4a3860",
];

#[derive(PartialEq, Eq, Serialize)]
pub(super) struct RustIdentity {
    rustup: PathBuf,
    rustup_digest: String,
    sysroot: PathBuf,
    rustc: PathBuf,
    version: String,
}

pub(super) struct Worker {
    home: PathBuf,
    cargo: PathBuf,
    rustup_home: PathBuf,
    bin: PathBuf,
    path: OsString,
}

impl Worker {
    pub(super) fn detect() -> Result<Self, ProofError> {
        let home = PathBuf::from(env::var_os("HOME").ok_or(ProofError::RustInfrastructure)?);
        let default_cargo = home.join(".cargo");
        let cargo = env::var_os("CARGO_HOME").map_or_else(|| default_cargo.clone(), PathBuf::from);
        let rustup_home =
            env::var_os("RUSTUP_HOME").map_or_else(|| home.join(".rustup"), PathBuf::from);
        let bin = rustup_bin(&cargo, &default_cargo)?;
        let path = env::join_paths([bin.as_path(), Path::new("/usr/bin")])
            .map_err(|_invalid_path| ProofError::RustInfrastructure)?;
        Ok(Self {
            home: home.canonicalize()?,
            cargo: cargo.canonicalize()?,
            rustup_home: rustup_home.canonicalize()?,
            bin,
            path,
        })
    }

    fn command(&self, program: &Path, cwd: &Path) -> Command {
        let mut command = Command::new(program);
        let _configured = command
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.home)
            .env("CARGO_HOME", &self.cargo)
            .env("RUSTUP_HOME", &self.rustup_home)
            .env("RUSTUP_AUTO_INSTALL", "0")
            .current_dir(cwd)
            .stdin(Stdio::null());
        command
    }

    pub(super) fn identify(&self, cwd: &Path) -> Result<RustIdentity, ProofError> {
        let rustup = self.bin.join("rustup");
        let rustup_digest = files::digest(File::open(&rustup)?)?;
        let selected = stdout(self.command(&rustup, cwd).args([
            "which",
            "--toolchain",
            VERUS_TOOLCHAIN,
            "rustc",
        ]))?;
        let rustc = canonical_absolute(selected.trim())?;
        let version = stdout(self.command(&rustc, cwd).args(["--version", "--verbose"]))?;
        let sysroot = stdout(self.command(&rustc, cwd).args(["--print", "sysroot"]))?;
        let sysroot = canonical_absolute(sysroot.trim())?;
        validate_rust_id(&version)?;
        Ok(RustIdentity { rustup, rustup_digest, sysroot, rustc, version })
    }

    pub(super) fn verify(
        &self,
        invocation: &Invocation,
        evidence: &Path,
    ) -> Result<(Observation, File), ProofError> {
        let mut command = self.command(Path::new("/usr/bin/prlimit"), &invocation.cwd);
        let _configured = capped_command(&mut command).arg(&invocation.verus).args(invocation.args);
        run(&mut command, evidence, WALL)
    }
}

fn rustup_bin(cargo: &Path, default_cargo: &Path) -> Result<PathBuf, ProofError> {
    [cargo.join("bin"), default_cargo.join("bin"), PathBuf::from("/usr/bin")]
        .into_iter()
        .find(|path| path.join("rustup").is_file())
        .ok_or(ProofError::RustInfrastructure)?
        .canonicalize()
        .map_err(ProofError::from)
}

fn canonical_absolute(text: &str) -> Result<PathBuf, ProofError> {
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err(ProofError::RustInfrastructure);
    }
    Ok(path.canonicalize()?)
}

fn validate_rust_id(version: &str) -> Result<(), ProofError> {
    if !RUST_ID.iter().all(|required| version.lines().filter(|line| line == required).count() == 1)
    {
        return Err(ProofError::RustInfrastructure);
    }
    Ok(())
}

fn capped_command(command: &mut Command) -> &mut Command {
    command.arg(format!("--fsize={LIMIT}:{LIMIT}")).arg("--")
}

fn stdout(command: &mut Command) -> Result<String, ProofError> {
    let output = probe(command, WALL)?;
    if !output.status.success() {
        return Err(ProofError::RustProbe(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    Ok(String::from_utf8(output.stdout)?)
}

#[derive(Serialize)]
pub(super) struct Invocation {
    pub(super) cwd: PathBuf,
    pub(super) verus: PathBuf,
    pub(super) args: [&'static str; 4],
}

#[derive(Debug, Serialize)]
pub(super) struct Observation {
    code: Option<i32>,
    signal: Option<i32>,
    timed_out: bool,
    output_limit: bool,
}

impl Observation {
    const fn execution(&self) -> Result<Execution, ProofError> {
        match (self.timed_out, self.output_limit, self.code) {
            (true, _, _) => Ok(Execution::TimedOut),
            (false, true, _) => Err(ProofError::OutputLimit),
            (false, false, Some(0)) => Ok(Execution::Success),
            _ => Ok(Execution::Failure),
        }
    }
}

pub(super) fn adjudicate(status: &Observation, stdout: File) -> Result<u64, ProofError> {
    let execution = status.execution()?;
    let bytes = if execution == Execution::Success {
        files::read_file(stdout, Path::new("verus.stdout"), LIMIT)?
    } else {
        Vec::new()
    };
    Ok(verdict::adjudicate(&bytes, execution, Custody::Current)?)
}

fn reap_timeout(child: &mut Child) -> Result<ExitStatus, ProofError> {
    let pid = Pid::from_raw(i32::try_from(child.id())?).ok_or(ProofError::ProcessGroup)?;
    match kill_process_group(pid, Signal::KILL) {
        Ok(()) | Err(Errno::SRCH) => (),
        Err(error) => return Err(error.into()),
    }
    Ok(child.wait()?)
}

fn probe(command: &mut Command, wall: Duration) -> Result<Output, ProofError> {
    let mut child =
        command.process_group(0).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    if child.wait_timeout(wall)?.is_none() {
        let _terminated = reap_timeout(&mut child)?;
        return Err(ProofError::RustProbe("timed out".to_owned()));
    }
    Ok(child.wait_with_output()?)
}

fn run(
    command: &mut Command,
    evidence: &Path,
    wall: Duration,
) -> Result<(Observation, File), ProofError> {
    let stdout = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(evidence.join("verus.stdout"))?;
    let stderr = File::create_new(evidence.join("verus.stderr"))?;
    let mut child =
        command.process_group(0).stdout(stdout.try_clone()?).stderr(stderr.try_clone()?).spawn()?;
    let (status, timed_out) = match child.wait_timeout(wall) {
        Ok(Some(status)) => (status, false),
        Ok(None) => (reap_timeout(&mut child)?, true),
        Err(error) => {
            let _terminated = reap_timeout(&mut child)?;
            return Err(ProofError::Io(error));
        }
    };
    stdout.sync_all()?;
    stderr.sync_all()?;
    let output_limit = stdout.metadata()?.len() >= LIMIT || stderr.metadata()?.len() >= LIMIT;
    Ok((
        Observation { code: status.code(), signal: status.signal(), timed_out, output_limit },
        stdout,
    ))
}
