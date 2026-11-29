use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use rustix::{
    fs::{self as unix, MemfdFlags, Mode, OFlags, ResolveFlags},
    io::Errno,
};

use super::ProofError;

const OPEN: OFlags = OFlags::RDONLY.union(OFlags::CLOEXEC).union(OFlags::NONBLOCK);
const OWNER: Mode = Mode::RUSR.union(Mode::WUSR).union(Mode::XUSR);

pub(super) fn open_absolute(path: &Path) -> Result<OwnedFd, ProofError> {
    let relative =
        path.strip_prefix("/").map_err(|_not_absolute| ProofError::AbsolutePath(path.into()))?;
    if relative.as_os_str().is_empty() {
        return Ok(unix::open("/", OPEN | OFlags::DIRECTORY, Mode::empty())?);
    }
    let root = unix::open("/", OPEN | OFlags::DIRECTORY, Mode::empty())?;
    directory(&root, relative)
}

fn confined(dir: &OwnedFd, path: &Path, flags: OFlags) -> Result<OwnedFd, ProofError> {
    unix::openat2(
        dir,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    )
    .map_err(|source| ProofError::Confined { path: path.into(), source })
}

pub(super) fn directory(dir: &OwnedFd, path: &Path) -> Result<OwnedFd, ProofError> {
    confined(dir, path, OPEN | OFlags::DIRECTORY)
}

pub(super) fn check_evidence_ancestry(root: &Path) -> Result<(), ProofError> {
    let uid = rustix::process::geteuid().as_raw();
    root.ancestors().try_for_each(|path| {
        let dir = File::from(open_absolute(path)?);
        let info = dir.metadata()?;
        let trusted_owner = info.uid() == 0 || info.uid() == uid;
        let private = info.mode() & 0o022 == 0;
        let protected_children = path != root && info.mode() & 0o1000 != 0;
        (trusted_owner && (private || protected_children))
            .then_some(())
            .ok_or_else(|| ProofError::MutableEvidence(path.into()))
    })
}

pub(super) fn evidence_dir(root: &OwnedFd) -> Result<OwnedFd, ProofError> {
    let root = File::from(root.try_clone()?);
    [".titania", "out", "production-proof"]
        .into_iter()
        .try_fold(root, |dir, name| protected_subdir(&dir, name))
        .map(OwnedFd::from)
}

fn protected_subdir(dir: &File, name: &str) -> Result<File, ProofError> {
    let fd = OwnedFd::from(dir.try_clone()?);
    match unix::mkdirat(&fd, name, OWNER) {
        Ok(()) => dir.sync_all()?,
        Err(Errno::EXIST) => (),
        Err(source) => return Err(ProofError::Confined { path: name.into(), source }),
    }
    let child = File::from(directory(&fd, Path::new(name))?);
    let metadata = child.metadata()?;
    if metadata.mode() & 0o022 != 0 || metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(ProofError::MutableEvidence(name.into()));
    }
    Ok(child)
}

pub(super) fn proc_path(fd: &OwnedFd) -> PathBuf {
    PathBuf::from("/proc/self/fd").join(fd.as_raw_fd().to_string())
}

fn regular(root: &OwnedFd, path: &Path) -> Result<File, ProofError> {
    let inode = confined(root, path, OFlags::PATH)?;
    let proc = proc_path(&inode);
    if !File::from(inode.try_clone()?).metadata()?.is_file() {
        return Err(ProofError::NotRegular(path.into()));
    }
    Ok(File::from(unix::open(proc, OPEN, Mode::empty())?))
}

pub(super) fn read(root: &OwnedFd, path: &Path, max: u64) -> Result<Vec<u8>, ProofError> {
    read_file(regular(root, path)?, path, max)
}

pub(super) fn read_file(mut file: File, path: &Path, max: u64) -> Result<Vec<u8>, ProofError> {
    file.rewind()?;
    let mut content = Vec::new();
    let _bytes_read = file.take(max).read_to_end(&mut content)?;
    check_size(u64::try_from(content.len())?, max, path)?;
    Ok(content)
}

pub(super) fn check_size(size: u64, exclusive_limit: u64, path: &Path) -> Result<(), ProofError> {
    if size >= exclusive_limit {
        return Err(ProofError::Limit(path.into()));
    }
    Ok(())
}

pub(super) fn digest(file: File) -> Result<String, ProofError> {
    let report =
        Command::new("/usr/bin/sha256sum").env_clear().stdin(Stdio::from(file)).output()?;
    let text = std::str::from_utf8(&report.stdout)?;
    text.strip_suffix("  -\n")
        .filter(|hash| {
            report.status.success()
                && hash.len() == 64
                && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .map(str::to_owned)
        .ok_or(ProofError::Hash)
}

pub(super) fn capture(
    root: &OwnedFd,
    name: &Path,
    copy: File,
    max: u64,
) -> Result<String, ProofError> {
    let mut input = regular(root, name)?.take(max);
    let size = io::copy(&mut input, &mut &copy)?;
    check_size(size, max, name)?;
    (&copy).rewind()?;
    digest(copy)
}

fn digest_destination() -> Result<File, ProofError> {
    const NAME: &std::ffi::CStr = c"titania-proof-digest";
    match unix::memfd_create(NAME, MemfdFlags::CLOEXEC | MemfdFlags::NOEXEC_SEAL) {
        Ok(fd) => Ok(File::from(fd)),
        Err(Errno::INVAL) => {
            let file = File::from(unix::memfd_create(NAME, MemfdFlags::CLOEXEC)?);
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            Ok(file)
        }
        Err(error) => Err(error.into()),
    }
}

pub(super) fn destination(
    root: Option<&Path>,
    name: &Path,
    executable: bool,
) -> Result<File, ProofError> {
    let Some(root) = root else {
        return digest_destination();
    };
    let path = root.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = fs::OpenOptions::new().read(true).write(true).create_new(true).open(path)?;
    if executable {
        file.set_permissions(fs::Permissions::from_mode(0o500))?;
    }
    Ok(file)
}

pub(super) fn record(path: &Path, bytes: &[u8]) -> Result<(), ProofError> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
