use std::{
    env,
    fs::{self, File},
    io::{self, Read},
    os::{fd::OwnedFd, unix::fs::DirBuilderExt},
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{
    ProofAcceptance, ProofError, files, snapshot,
    worker::{self, Invocation, RustIdentity, Worker},
};

#[derive(Serialize)]
struct Inputs {
    workspace: snapshot::Manifest,
    tool: snapshot::Manifest,
    tool_root: PathBuf,
    rust: RustIdentity,
    runner_digest: String,
    invocation: Invocation,
}

struct Verified {
    workspace: snapshot::Manifest,
    inputs_sha256: String,
    count: u64,
}

#[derive(Serialize)]
#[serde(tag = "verdict", rename_all = "lowercase")]
enum Decision<'a> {
    Pass { verified: u64, inputs_sha256: &'a str },
    Deny { reason: String },
}

pub(super) fn verify(root: &Path) -> Result<ProofAcceptance, ProofError> {
    files::check_evidence_ancestry(root)?;
    let root_fd = files::open_absolute(root)?;
    let output_fd = files::evidence_dir(&root_fd)?;
    let output = files::proc_path(&output_fd);
    let entry = private_directory("attempt-", &output)?;
    let name = entry.file_name().ok_or(ProofError::Drift)?;
    let attempt_fd = files::directory(&output_fd, Path::new(name))?;
    let attempt_dir = files::proc_path(&attempt_fd);
    let result = attempt(&root_fd, &attempt_dir).and_then(|verified| confirm(root, verified));
    let decision = match &result {
        Ok(verified) => {
            Decision::Pass { verified: verified.count, inputs_sha256: &verified.inputs_sha256 }
        }
        Err(error) => Decision::Deny { reason: error.to_string() },
    };
    let evidence = root.join(".titania/out/production-proof").join(name);
    publish(&attempt_fd, &output_fd, &decision)?;
    result.map(|verified| ProofAcceptance { verified: verified.count, evidence })
}

fn private_directory(prefix: &str, parent: &Path) -> Result<PathBuf, ProofError> {
    let mut random = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let nonce = u128::from_ne_bytes(random);
    let path = parent.join(format!("{prefix}{nonce:032x}"));
    fs::DirBuilder::new().mode(0o700).create(&path)?;
    Ok(path)
}

struct ScratchDirectory(Option<PathBuf>);

impl ScratchDirectory {
    fn close(mut self) -> io::Result<()> {
        self.0.take().map_or(Ok(()), fs::remove_dir_all)
    }
}

impl Drop for ScratchDirectory {
    fn drop(&mut self) {
        let _cleanup_result = self.0.take().map_or(Ok(()), fs::remove_dir_all);
    }
}

fn publish(attempt: &OwnedFd, output: &OwnedFd, decision: &Decision<'_>) -> Result<(), ProofError> {
    let path = files::proc_path(attempt);
    let dir = File::from(attempt.try_clone()?);
    dir.sync_all()?;
    File::from(output.try_clone()?).sync_all()?;
    record(&path, "verdict.pending", decision)?;
    let published = path.join("verdict.json");
    fs::rename(path.join("verdict.pending"), &published)?;
    if let Err(error) = dir.sync_all() {
        fs::remove_file(published)?;
        return Err(ProofError::Io(error));
    }
    Ok(())
}

fn record(evidence: &Path, name: &str, value: &impl Serialize) -> Result<(), ProofError> {
    files::record(&evidence.join(name), &serde_json::to_vec_pretty(value)?)
}

fn attempt(root_fd: &OwnedFd, evidence: &Path) -> Result<Verified, ProofError> {
    let work = ScratchDirectory(Some(private_directory("titania-proof-", Path::new("/tmp"))?));
    let path = work.0.as_deref().ok_or(ProofError::Drift)?;
    let result = verify_snapshot(root_fd, path, evidence);
    work.close()?;
    result
}

fn prepare(root: &OwnedFd, work: &Path) -> Result<(Inputs, Worker), ProofError> {
    let cwd = work.join("workspace");
    let workspace = snapshot::source(root, Some(&cwd))?;
    snapshot::audit_and_pin(&cwd, &workspace)?;
    let tool_root = PathBuf::from(env::var_os("TITANIA_VERUS_ROOT").ok_or(ProofError::ToolRoot)?);
    let distribution = work.join("verus");
    let tool = snapshot::tool(&files::open_absolute(&tool_root)?, Some(&distribution))?;
    let worker = Worker::detect()?;
    let rust = worker.identify(&cwd)?;
    let runner_digest = files::digest(File::open("/proc/self/exe")?)?;
    let invocation = Invocation {
        cwd,
        verus: distribution.join("verus"),
        args: ["--no-cheating", "--output-json", "--crate-type=lib", snapshot::RECEIPT],
    };
    Ok((Inputs { workspace, tool, tool_root, rust, runner_digest, invocation }, worker))
}

fn verify_snapshot(
    root_fd: &OwnedFd,
    work: &Path,
    evidence: &Path,
) -> Result<Verified, ProofError> {
    let (inputs, worker) = prepare(root_fd, work)?;
    record(evidence, "inputs.json", &inputs)?;
    let (status, stdout) = worker.verify(&inputs.invocation, evidence)?;
    record(evidence, "status.json", &status)?;
    let count = worker::adjudicate(&status, stdout)?;
    confirm_tool(&inputs, &worker)?;
    let inputs_sha256 = files::digest(File::open(evidence.join("inputs.json"))?)?;
    Ok(Verified { workspace: inputs.workspace, inputs_sha256, count })
}

fn confirm_tool(inputs: &Inputs, worker: &Worker) -> Result<(), ProofError> {
    let tool = snapshot::tool(&files::open_absolute(&inputs.tool_root)?, None)?;
    let rust = worker.identify(&inputs.invocation.cwd)?;
    if tool == inputs.tool && rust == inputs.rust { Ok(()) } else { Err(ProofError::Drift) }
}

fn confirm(root: &Path, verified: Verified) -> Result<Verified, ProofError> {
    let live = snapshot::source(&files::open_absolute(root)?, None)?;
    if live == verified.workspace { Ok(verified) } else { Err(ProofError::Drift) }
}

#[cfg(test)]
mod tests {
    use super::ScratchDirectory;

    #[test]
    fn dropping_a_scratch_directory_removes_it() {
        let parent = tempfile::tempdir().expect("tempdir");
        let scratch = parent.path().join("scratch");
        std::fs::create_dir(&scratch).expect("create scratch");
        std::fs::write(scratch.join("partial"), "x").expect("seed scratch");
        drop(ScratchDirectory(Some(scratch.clone())));
        assert!(!scratch.exists());
    }
}
