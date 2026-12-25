use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(crate) fn write_output(path: &Path, content: &str) -> io::Result<()> {
    match fs::metadata(path) {
        Ok(target) if !target.is_file() => fs::write(path, content),
        _ if path.is_symlink() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the output path is a symbolic link; name the real file",
        )),
        _ => write_atomically(path, content),
    }
}

pub(crate) fn write_atomically(path: &Path, content: &str) -> io::Result<()> {
    let temp = temp_path_for(path)?;
    write_temp(&temp, path, content)
        .and_then(|()| fs::rename(&temp, path))
        .map_err(|error| discard_temp(&temp, error))
}

fn discard_temp(temp: &Path, error: io::Error) -> io::Error {
    match fs::remove_file(temp) {
        Ok(()) => error,
        Err(cleanup) if cleanup.kind() == io::ErrorKind::NotFound => error,
        Err(cleanup) => io::Error::other(format!(
            "{error}; removing temporary file {} also failed: {cleanup}",
            temp.display()
        )),
    }
}

fn temp_path_for(path: &Path) -> io::Result<PathBuf> {
    let Some(name) = path.file_name() else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"));
    };
    let mut temp_name = OsString::from(".");
    temp_name.push(name);
    temp_name.push(format!(".tmp-{}", std::process::id()));
    Ok(path.with_file_name(temp_name))
}

fn write_temp(temp: &Path, target: &Path, content: &str) -> io::Result<()> {
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(temp)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()?;
    copy_permissions(target, temp)
}

fn copy_permissions(target: &Path, temp: &Path) -> io::Result<()> {
    match fs::metadata(target) {
        Ok(metadata) => fs::set_permissions(temp, metadata.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{discard_temp, write_atomically, write_output};

    fn entries(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read dir")
            .map(|entry| entry.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    #[test]
    fn an_output_link_is_refused_and_its_target_is_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("private");
        fs::write(&target, "keep").expect("seed");
        for (name, points_to) in [("link", "private"), ("dangling", "absent")] {
            let link = dir.path().join(name);
            std::os::unix::fs::symlink(dir.path().join(points_to), &link).expect("link");
            assert!(write_output(&link, "new").is_err());
        }
        assert_eq!(fs::read_to_string(&target).expect("read"), "keep");
        assert!(!dir.path().join("absent").exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_output_device_is_written_and_not_replaced() {
        use std::os::unix::fs::FileTypeExt;

        let null = std::path::Path::new("/dev/null");
        write_output(null, "x").expect("device");
        assert!(fs::metadata(null).expect("metadata").file_type().is_char_device());
    }

    #[test]
    fn creates_a_new_file_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("exceptions.toml");
        write_atomically(&path, "a = 1\n").expect("write");
        assert_eq!(fs::read_to_string(&path).expect("read"), "a = 1\n");
        assert_eq!(entries(dir.path()), vec![String::from("exceptions.toml")]);
    }

    #[test]
    fn replaces_an_existing_file_in_full() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("exceptions.toml");
        fs::write(&path, "old content that is longer\n").expect("seed");
        write_atomically(&path, "new\n").expect("write");
        assert_eq!(fs::read_to_string(&path).expect("read"), "new\n");
        assert_eq!(entries(dir.path()), vec![String::from("exceptions.toml")]);
    }

    #[test]
    fn a_failed_rename_leaves_the_target_and_no_temp_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("occupied");
        fs::create_dir(&target).expect("dir target");
        fs::write(target.join("keep"), "x").expect("seed");
        assert!(write_atomically(&target, "content").is_err());
        assert!(target.join("keep").exists());
        assert_eq!(entries(dir.path()), vec![String::from("occupied")]);
    }

    #[test]
    fn a_path_without_file_name_is_refused() {
        assert!(write_atomically(std::path::Path::new("/"), "x").is_err());
    }

    #[test]
    fn discarding_a_missing_temp_file_keeps_the_original_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join(".never-written.tmp");
        let error = discard_temp(&missing, std::io::Error::other("rename failed"));
        assert_eq!(error.to_string(), "rename failed");
    }

    #[test]
    fn a_temp_file_that_cannot_be_removed_is_reported_with_the_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let stuck = dir.path().join(".stuck.tmp");
        fs::create_dir(&stuck).expect("dir in place of temp file");
        let error = discard_temp(&stuck, std::io::Error::other("rename failed"));
        let message = error.to_string();
        assert!(message.starts_with("rename failed; removing temporary file "), "{message}");
    }
}
