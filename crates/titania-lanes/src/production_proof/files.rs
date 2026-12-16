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

#[cfg(test)]
mod tests {
    use super::{
        check_evidence_ancestry, check_size, destination, evidence_dir, open_absolute, read,
    };
    use crate::production_proof::ProofError;
    use rustix::io::FdFlags;
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
    };

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("titania-proof-files-{label}-{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir(&dir).expect("scratch dir");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("private scratch");
        dir
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set mode");
    }

    fn cleanup(dir: &Path) {
        drop(fs::remove_dir_all(dir));
    }

    #[test]
    fn opened_root_is_close_on_exec() {
        let fd = open_absolute(Path::new("/")).expect("open root");
        let flags = rustix::io::fcntl_getfd(&fd).expect("fd flags");
        assert!(flags.contains(FdFlags::CLOEXEC));
        assert!(matches!(open_absolute(Path::new("relative")), Err(ProofError::AbsolutePath(_))));
    }

    #[test]
    fn digest_destination_is_close_on_exec() {
        let file = destination(None, Path::new("ignored"), false).expect("memfd");
        let flags = rustix::io::fcntl_getfd(&file).expect("fd flags");
        assert!(flags.contains(FdFlags::CLOEXEC));
    }

    #[test]
    fn private_root_under_a_sticky_shared_directory_is_trusted() {
        let root = scratch("ancestry-ok");
        assert!(check_evidence_ancestry(&root).is_ok());
        cleanup(&root);
    }

    #[test]
    fn shared_writable_root_is_rejected_even_when_sticky() {
        let root = scratch("ancestry-root-sticky");
        set_mode(&root, 0o1777);
        assert!(matches!(check_evidence_ancestry(&root), Err(ProofError::MutableEvidence(_))));
        set_mode(&root, 0o777);
        assert!(matches!(check_evidence_ancestry(&root), Err(ProofError::MutableEvidence(_))));
        cleanup(&root);
    }

    #[test]
    fn shared_writable_ancestor_without_sticky_bit_is_rejected() {
        let outer = scratch("ancestry-ancestor");
        let root = outer.join("evidence");
        fs::create_dir(&root).expect("root");
        set_mode(&root, 0o700);
        set_mode(&outer, 0o777);
        assert!(matches!(check_evidence_ancestry(&root), Err(ProofError::MutableEvidence(_))));
        set_mode(&outer, 0o1777);
        assert!(check_evidence_ancestry(&root).is_ok());
        cleanup(&outer);
    }

    #[test]
    fn ancestor_owned_by_another_user_is_rejected() {
        if rustix::process::geteuid().as_raw() != 0 {
            return;
        }
        let outer = scratch("ancestry-owner");
        let root = outer.join("evidence");
        fs::create_dir(&root).expect("root");
        set_mode(&root, 0o700);
        std::os::unix::fs::chown(&outer, Some(4242), Some(4242)).expect("chown");
        assert!(matches!(check_evidence_ancestry(&root), Err(ProofError::MutableEvidence(_))));
        cleanup(&outer);
    }

    #[test]
    fn evidence_dir_is_created_private_and_reused() {
        let root = scratch("evidence-dir");
        let fd = open_absolute(&root).expect("open root");
        assert!(evidence_dir(&fd).is_ok());
        assert!(evidence_dir(&fd).is_ok());
        assert!(root.join(".titania/out/production-proof").is_dir());
        cleanup(&root);
    }

    #[test]
    fn shared_writable_evidence_subdir_is_rejected() {
        let root = scratch("evidence-shared");
        fs::create_dir(root.join(".titania")).expect("subdir");
        set_mode(&root.join(".titania"), 0o777);
        let fd = open_absolute(&root).expect("open root");
        assert!(matches!(evidence_dir(&fd), Err(ProofError::MutableEvidence(_))));
        cleanup(&root);
    }

    #[test]
    fn read_returns_regular_file_content_and_rejects_directories() {
        let root = scratch("read");
        fs::write(root.join("input.txt"), b"proof").expect("write");
        fs::create_dir(root.join("nested")).expect("nested");
        let fd = open_absolute(&root).expect("open root");
        assert_eq!(read(&fd, Path::new("input.txt"), 64).expect("read"), b"proof");
        assert!(matches!(read(&fd, Path::new("nested"), 64), Err(ProofError::NotRegular(_))));
        assert!(matches!(read(&fd, Path::new("input.txt"), 5), Err(ProofError::Limit(_))));
        cleanup(&root);
    }

    #[test]
    fn size_limit_is_exclusive() {
        let path = Path::new("x");
        assert!(check_size(4, 5, path).is_ok());
        assert!(matches!(check_size(5, 5, path), Err(ProofError::Limit(_))));
        assert!(matches!(check_size(6, 5, path), Err(ProofError::Limit(_))));
    }

    #[test]
    fn opened_subdirectories_are_close_on_exec() {
        let dir = scratch("cloexec-sub");
        let fd = open_absolute(&dir).expect("open scratch dir");
        let flags = rustix::io::fcntl_getfd(&fd).expect("fd flags");
        assert!(flags.contains(FdFlags::CLOEXEC));
        cleanup(&dir);
    }

    #[test]
    fn a_regular_file_is_not_opened_as_a_directory() {
        let dir = scratch("not-a-dir");
        let file = dir.join("plain");
        fs::write(&file, b"x").expect("write file");
        assert!(matches!(open_absolute(&file), Err(ProofError::Confined { .. })));
        cleanup(&dir);
    }

    #[test]
    fn a_symlinked_directory_is_refused() {
        let dir = scratch("symlinked");
        fs::create_dir(dir.join("real")).expect("real dir");
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).expect("symlink");
        assert!(matches!(open_absolute(&dir.join("link")), Err(ProofError::Confined { .. })));
        cleanup(&dir);
    }
}
